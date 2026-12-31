use crate::annotations::AnnotationBridge;
use crate::annotations_park::ParkedAnnotations;
use crate::compile::PlanBrickCache;
use crate::focus::{FocusEstimateCache, FocusRoiEstimate, default_focus_half_extent_norm};
use crate::playback::{ParkedPlayback, PlaybackController};
use crate::residency::ResidencyManager;
use crate::session::ViewerSession;
use crate::state::{MemoryBudgets, ViewerState};
use m4d_format::PackageReader;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

pub struct RelocateError {
    pub session: Option<Box<ViewerSession>>,
    pub message: String,
    pub relocated_to: Option<PathBuf>,
}

pub struct ParkedSession {
    pub path: PathBuf,
    pub dataset_name: String,
    pub package_id: uuid::Uuid,
    pub dimensions_xyz: [u32; 3],
    pub state: ViewerState,
    pub playback: ParkedPlayback,
    pub auto_contrast_stage: Vec<usize>,
    pub annotations: ParkedAnnotations,
}

impl ParkedSession {
    pub fn has_unsaved_seg(&self) -> bool {
        self.annotations.has_unsaved_seg()
    }

    pub fn has_unsaved_tracks(&self) -> bool {
        self.annotations.has_unsaved_tracks()
    }
    pub fn has_unsaved_rois(&self) -> bool {
        self.annotations.has_unsaved_rois()
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.annotations.has_unsaved_changes()
    }

    pub fn close_clean(&mut self) {
        self.annotations.close_clean();
    }
}

impl ViewerSession {
    pub fn park(self) -> ParkedSession {
        let dataset_name = self.reader.manifest().dataset_name.clone();
        let package_id = self.reader.manifest().package_identifier;
        let dimensions_xyz = self.reader.manifest().dimensions_xyz;
        let playback = self.playback.park();
        let annotations = self.annotations.park();
        let mut state = self.state;
        state.hover = None;
        state.hover_panel = None;
        state.is_interacting = false;
        state.camera.end_drag();
        state.slices.end_drag();
        state.focus_roi.draft_bounds = None;
        ParkedSession {
            path: self.path,
            dataset_name,
            package_id,
            dimensions_xyz,
            state,
            playback,
            auto_contrast_stage: self.auto_contrast_stage,
            annotations,
        }
    }

    pub fn resume(
        mut parked: ParkedSession,
        budgets: MemoryBudgets,
    ) -> Result<Self, (Box<ParkedSession>, String)> {
        let reader = match PackageReader::open(&parked.path) {
            Ok(r) => Arc::new(r),
            Err(err) => return Err((Box::new(parked), err.to_string())),
        };
        let m = reader.manifest();
        if m.package_identifier != parked.package_id
            || m.channels.len() != parked.state.channels.len()
            || m.timepoint_count != parked.state.timepoint_count
            || m.dimensions_xyz != parked.dimensions_xyz
        {
            return Err((
                Box::new(parked),
                "Package on disk changed while tab was inactive".to_string(),
            ));
        }
        let annotations = match AnnotationBridge::resume(
            parked.path.clone(),
            reader.manifest().clone(),
            parked.annotations,
        ) {
            Ok(bridge) => bridge,
            Err((ann, err)) => {
                parked.annotations = *ann;
                return Err((Box::new(parked), err.to_string()));
            }
        };
        let histograms = reader.histograms().to_vec();
        let mut state = parked.state;
        state.budgets = budgets;
        state.hover = None;
        state.hover_panel = None;
        state.is_interacting = false;
        state.camera.end_drag();
        state.slices.end_drag();
        state.focus_roi.draft_bounds = None;
        state.channels_dirty = true;
        state.mark_all_dirty();
        let residency = ResidencyManager::new(Arc::clone(&reader), budgets.ram_bytes);
        let playback = PlaybackController::from_parked(parked.playback);
        Ok(Self {
            path: parked.path,
            reader,
            state,
            residency,
            playback,
            histograms,
            auto_contrast_stage: parked.auto_contrast_stage,
            last_published_volume_lod: 0,
            last_target_volume_lod: None,
            last_slice_viewports: [[0, 0]; 3],
            last_slice_non_const_slots: 0,
            plan_cache: PlanBrickCache::default(),
            focus_estimate_cache: FocusEstimateCache::default(),
            annotations,
            opened_at: Instant::now(),
            last_track_pulse: Instant::now(),
            motion_3d_until: None,
            published_panel_targets: [None; 4],
            wakeup: None,
        })
    }

    pub fn relocate_package_path<F>(self, relocate: F) -> Result<(Self, bool), RelocateError>
    where
        F: FnOnce(&std::path::Path) -> Result<Option<PathBuf>, String>,
    {
        if self.annotations.is_seg_job_running() || self.annotations.has_active_seg_stroke() {
            return Err(RelocateError {
                session: Some(Box::new(self)),
                message: "Wait for active segmentation edit to finish before saving dataset"
                    .to_string(),
                relocated_to: None,
            });
        }
        let Self {
            path: old_path,
            reader,
            mut state,
            residency,
            mut playback,
            histograms,
            auto_contrast_stage,
            last_published_volume_lod,
            last_target_volume_lod,
            last_slice_viewports,
            last_slice_non_const_slots,
            plan_cache,
            focus_estimate_cache,
            mut annotations,
            opened_at,
            last_track_pulse,
            motion_3d_until,
            published_panel_targets,
            wakeup,
        } = self;

        annotations.stop_all_roi_workers_and_join();
        drop(residency);
        drop(reader);

        let relocate_res = relocate(&old_path);
        match relocate_res {
            Ok(Some(new_path)) => match PackageReader::open(&new_path) {
                Ok(new_reader) => {
                    let reader = Arc::new(new_reader);
                    let mut residency =
                        ResidencyManager::new(Arc::clone(&reader), state.budgets.ram_bytes);
                    residency.set_wakeup(wakeup.clone());
                    annotations.set_package_dir(new_path.clone());
                    state.mark_all_dirty();
                    if playback.is_playing() {
                        playback.reprepare();
                    }
                    Ok((
                        Self {
                            path: new_path,
                            reader,
                            state,
                            residency,
                            playback,
                            histograms,
                            auto_contrast_stage,
                            last_published_volume_lod,
                            last_target_volume_lod,
                            last_slice_viewports,
                            last_slice_non_const_slots,
                            plan_cache,
                            focus_estimate_cache,
                            annotations,
                            opened_at,
                            last_track_pulse,
                            motion_3d_until,
                            published_panel_targets,
                            wakeup,
                        },
                        true,
                    ))
                }
                Err(err) => Err(RelocateError {
                    session: None,
                    message: format!("Saved package could not be reopened: {err}"),
                    relocated_to: Some(new_path),
                }),
            },
            Ok(None) => match PackageReader::open(&old_path) {
                Ok(reopened) => {
                    let reader = Arc::new(reopened);
                    let mut residency =
                        ResidencyManager::new(Arc::clone(&reader), state.budgets.ram_bytes);
                    residency.set_wakeup(wakeup.clone());
                    state.mark_all_dirty();
                    if playback.is_playing() {
                        playback.reprepare();
                    }
                    Ok((
                        Self {
                            path: old_path,
                            reader,
                            state,
                            residency,
                            playback,
                            histograms,
                            auto_contrast_stage,
                            last_published_volume_lod,
                            last_target_volume_lod,
                            last_slice_viewports,
                            last_slice_non_const_slots,
                            plan_cache,
                            focus_estimate_cache,
                            annotations,
                            opened_at,
                            last_track_pulse,
                            motion_3d_until,
                            published_panel_targets,
                            wakeup,
                        },
                        false,
                    ))
                }
                Err(err) => Err(RelocateError {
                    session: None,
                    message: format!("Failed to reopen temporary package: {err}"),
                    relocated_to: None,
                }),
            },
            Err(reloc_err) => match PackageReader::open(&old_path) {
                Ok(reopened) => {
                    let reader = Arc::new(reopened);
                    let mut residency =
                        ResidencyManager::new(Arc::clone(&reader), state.budgets.ram_bytes);
                    residency.set_wakeup(wakeup.clone());
                    state.mark_all_dirty();
                    if playback.is_playing() {
                        playback.reprepare();
                    }
                    Err(RelocateError {
                        session: Some(Box::new(Self {
                            path: old_path,
                            reader,
                            state,
                            residency,
                            playback,
                            histograms,
                            auto_contrast_stage,
                            last_published_volume_lod,
                            last_target_volume_lod,
                            last_slice_viewports,
                            last_slice_non_const_slots,
                            plan_cache,
                            focus_estimate_cache,
                            annotations,
                            opened_at,
                            last_track_pulse,
                            motion_3d_until,
                            published_panel_targets,
                            wakeup,
                        })),
                        message: reloc_err,
                        relocated_to: None,
                    })
                }
                Err(reopen_err) => Err(RelocateError {
                    session: None,
                    message: format!(
                        "{reloc_err}; failed to reopen temporary package: {reopen_err}"
                    ),
                    relocated_to: None,
                }),
            },
        }
    }

    pub fn rebind_package_path(&mut self, new_path: PathBuf) -> Result<(), String> {
        if self.annotations.is_seg_job_running() || self.annotations.has_active_seg_stroke() {
            return Err(
                "Wait for active segmentation edit to finish before saving dataset".to_string(),
            );
        }
        let new_reader = Arc::new(PackageReader::open(&new_path).map_err(|e| e.to_string())?);
        if new_reader.manifest().package_identifier != self.reader.manifest().package_identifier {
            return Err("Saved package identifier does not match active session".to_string());
        }
        let mut new_residency =
            ResidencyManager::new(Arc::clone(&new_reader), self.state.budgets.ram_bytes);
        new_residency.set_wakeup(self.wakeup.clone());
        self.annotations.stop_all_roi_workers_and_join();
        self.residency = new_residency;
        self.reader = new_reader;
        self.path = new_path.clone();
        self.annotations.set_package_dir(new_path);
        self.state.mark_all_dirty();
        if self.playback.is_playing() {
            self.playback.reprepare();
        }
        Ok(())
    }

    pub fn estimate_focus_roi(&mut self, atlas_slot_capacity: usize) -> FocusRoiEstimate {
        let visible_channels: Vec<u32> = self
            .state
            .channels
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.visible.then_some(i as u32))
            .take(m4d_render::MAX_VOLUME_CHANNELS)
            .collect();
        let slice_slots = if self.state.layout.shows(crate::state::PanelKind::Volume3D) {
            self.last_slice_non_const_slots
        } else {
            0
        };
        let usable_slots = ((atlas_slot_capacity * 9) / 10)
            .saturating_sub(slice_slots)
            .max(1);
        self.focus_estimate_cache.get_or_compute(
            &self.reader,
            self.state.timepoint,
            &visible_channels,
            self.state.focus_roi.display_bounds(),
            usable_slots,
        )
    }

    pub fn default_focus_half_extent_norm(&self, atlas_slot_capacity: usize) -> [f64; 3] {
        let vis = self
            .state
            .channels
            .iter()
            .filter(|c| c.visible)
            .count()
            .min(m4d_render::MAX_VOLUME_CHANNELS);
        default_focus_half_extent_norm(self.reader.manifest(), vis, atlas_slot_capacity)
    }
}
