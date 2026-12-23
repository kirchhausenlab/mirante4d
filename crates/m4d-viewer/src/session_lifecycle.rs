use crate::annotations::{AnnotationBridge, ParkedAnnotations};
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
        })
    }

    pub fn estimate_focus_roi(&mut self, atlas_slot_capacity: usize) -> FocusRoiEstimate {
        let visible_channels: Vec<u32> = self
            .state
            .channels
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.visible.then_some(i as u32))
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
        let vis = self.state.channels.iter().filter(|c| c.visible).count();
        default_focus_half_extent_norm(self.reader.manifest(), vis, atlas_slot_capacity)
    }
}
