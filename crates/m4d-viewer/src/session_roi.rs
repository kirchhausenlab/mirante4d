use crate::commands::ViewerCommand;
use crate::roi_geom::{
    build_roi_overlay_lines_3d, roi_intersects_slice_plane, roi_to_focus_bounds,
};
use crate::roi_jobs::{LiveProfileRequest, MeasureJobKind};
use crate::roi_results::{MeasureSourceRef, PlotChannelSeries, PlotData, PlotMetric};
use crate::session::ViewerSession;
use crate::state::{ActiveTool, ChannelSelection, PanelKind, SegToolKind};
use glam::DVec3;
use m4d_annotations::{
    ActiveRoi, AnnotationError, RoiRecord, RoiShape, SegmentationChannel, TrackChannel,
};
use m4d_render::OverlayLine;
use std::collections::HashSet;
use std::sync::Arc;

impl ViewerSession {
    pub fn overlay_lines_for_3d(&self, displayed_t: u32) -> Vec<OverlayLine> {
        let saved = self.annotations.roi_records();
        build_roi_overlay_lines_3d(
            self.annotations.active_roi(),
            &saved,
            self.annotations.show_all_rois,
            displayed_t,
        )
    }

    pub fn physical_unit_scale_and_symbol(&self) -> (f64, String) {
        let manifest = self.reader.manifest();
        match self.state.effective_physical_unit(manifest) {
            Some(unit) => (1.0 / unit.micrometers_per_unit(), unit.symbol().to_string()),
            None => (1.0, "vox".to_string()),
        }
    }

    pub fn select_saved_roi(&mut self, id: u32, center_3d: bool) {
        let _ = self.annotations.finish_seg_stroke(false);
        self.state.bump_tool_epoch();
        let rec = self
            .annotations
            .rois()
            .and_then(|s| s.get_roi(id).ok().flatten());
        let Some(rec) = rec else {
            return;
        };
        if let Some(t) = rec.timepoint {
            self.playback.pause();
            self.dispatch(ViewerCommand::SetTimepoint(t));
        }
        if let Some(store) = self.annotations.rois_mut() {
            store.set_active_roi_live(Some(ActiveRoi {
                shape: rec.shape,
                timepoint: rec.timepoint,
                linked_saved_id: Some(rec.id),
            }));
        }
        let centroid = DVec3::from_array(rec.shape.centroid());
        if center_3d {
            self.dispatch(ViewerCommand::Center3DOn(centroid));
        } else {
            let dims = self.reader.manifest().dimensions_xyz;
            let sp = self.reader.manifest().effective_spacing_micrometers();
            let mut intersected = false;
            if let Some(fa) = rec.shape.flat_local_axis() {
                let roi_n = rec.shape.local_axes()[fa];
                let mut found_parallel = false;
                for sk in [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz] {
                    if !self.state.layout.shows(sk) {
                        continue;
                    }
                    let svp = self.last_slice_viewports[sk.index()];
                    let vp = if svp[0] > 0 && svp[1] > 0 {
                        svp
                    } else {
                        [512, 512]
                    };
                    let plane = self.state.slices.to_slice_plane(sk, vp);
                    if roi_n.dot(plane.normal().normalize_or_zero()).abs()
                        > m4d_annotations::ALIGNED_AXIS_DOT_MIN
                    {
                        found_parallel = true;
                        intersected = roi_intersects_slice_plane(rec.shape, &plane, dims, sp);
                        break;
                    }
                }
                if !found_parallel {
                    for sk in [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz] {
                        if !self.state.layout.shows(sk) {
                            continue;
                        }
                        let svp = self.last_slice_viewports[sk.index()];
                        let vp = if svp[0] > 0 && svp[1] > 0 {
                            svp
                        } else {
                            [512, 512]
                        };
                        let plane = self.state.slices.to_slice_plane(sk, vp);
                        if roi_intersects_slice_plane(rec.shape, &plane, dims, sp) {
                            intersected = true;
                            break;
                        }
                    }
                }
            } else {
                for sk in [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz] {
                    if !self.state.layout.shows(sk) {
                        continue;
                    }
                    let svp = self.last_slice_viewports[sk.index()];
                    let vp = if svp[0] > 0 && svp[1] > 0 {
                        svp
                    } else {
                        [512, 512]
                    };
                    let plane = self.state.slices.to_slice_plane(sk, vp);
                    if roi_intersects_slice_plane(rec.shape, &plane, dims, sp) {
                        intersected = true;
                        break;
                    }
                }
            }
            if !intersected {
                self.state
                    .slices
                    .center_on(centroid, self.reader.manifest());
                self.state.volume_params.axes_origin_world = Some(self.state.slices.cursor_world);
                self.state.mark_slices_dirty();
            }
        }
        self.state.mark_all_dirty();
    }

    pub fn align_slice_to_active_roi(&mut self) -> bool {
        let Some(active) = self.annotations.active_roi() else {
            return false;
        };
        if matches!(active.shape, RoiShape::Line { .. }) {
            return false;
        }
        let target_panel = if self.state.active_panel.is_slice()
            && self.state.layout.shows(self.state.active_panel)
        {
            self.state.active_panel
        } else if let Some(sk) = [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz]
            .into_iter()
            .find(|&k| self.state.layout.shows(k))
        {
            sk
        } else {
            return false;
        };
        let q_xy = glam::DQuat::IDENTITY;
        let q_xz = glam::DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2);
        let q_yz = glam::DQuat::from_rotation_y(-std::f64::consts::FRAC_PI_2);
        let q_panel = match target_panel {
            PanelKind::Xz => q_xz,
            PanelKind::Yz => q_yz,
            _ => q_xy,
        };
        let q = active.shape.quat();
        let q_roi_frame = match active.shape.flat_local_axis() {
            Some(1) => (q * q_xz).normalize(),
            Some(0) => (q * q_yz).normalize(),
            _ => q,
        };
        let rotation = (q_roi_frame * q_panel.inverse()).normalize();
        let center_world = DVec3::from_array(active.shape.centroid());
        self.dispatch(ViewerCommand::AlignSlicesToFrame {
            center_world,
            rotation,
        });
        true
    }

    pub fn cycle_saved_roi(&mut self, delta: i32) {
        let list = self.annotations.roi_records();
        if list.is_empty() {
            return;
        }
        let cur = self
            .annotations
            .active_roi()
            .and_then(|a| a.linked_saved_id);
        let pos = cur
            .and_then(|id| list.iter().position(|r| r.id == id))
            .unwrap_or(0);
        let next = (pos as i32 + delta).rem_euclid(list.len() as i32) as usize;
        self.select_saved_roi(list[next].id, false);
    }

    pub fn send_active_roi_to_focus(&mut self) -> bool {
        let Some(active) = self.annotations.active_roi().cloned() else {
            return false;
        };
        let dims = self.reader.manifest().dimensions_xyz;
        let sp = self.reader.manifest().effective_spacing_micrometers();
        let bounds = roi_to_focus_bounds(active.shape, dims, sp);
        self.dispatch(ViewerCommand::SetFocusRoiBounds(bounds));
        self.dispatch(ViewerCommand::SetFocusRoiShowBox(true));
        true
    }

    pub fn create_seg_channel(
        &mut self,
        name: &str,
    ) -> Result<SegmentationChannel, AnnotationError> {
        let ch = self.annotations.create_seg_channel(name)?;
        if self.state.active_tool == ActiveTool::Hand {
            self.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                SegToolKind::PaintBrush,
            )));
        }
        self.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            ch.id,
        )));
        Ok(ch)
    }

    pub fn delete_seg_channel(&mut self, ch_id: u32) -> Result<(), AnnotationError> {
        let deleting_selected =
            matches!(self.state.selection, ChannelSelection::Segmentation(id) if id == ch_id);
        if deleting_selected && matches!(self.state.active_tool, ActiveTool::Seg(_)) {
            self.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
        }
        self.annotations.delete_seg_channel(ch_id)?;
        self.reconcile_selection();
        self.state.mark_all_dirty();
        Ok(())
    }

    pub fn create_track_channel(&mut self, name: &str) -> Result<TrackChannel, AnnotationError> {
        let ch = self.annotations.create_track_channel(name)?;
        self.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(ch.id)));
        Ok(ch)
    }

    pub fn delete_track_channel(&mut self, ch_id: u32) -> Result<(), AnnotationError> {
        let deleting_selected =
            matches!(self.state.selection, ChannelSelection::Tracks(id) if id == ch_id);
        if deleting_selected && matches!(self.state.active_tool, ActiveTool::Track(_)) {
            self.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
        }
        self.annotations.delete_track_channel(ch_id)?;
        self.reconcile_selection();
        self.state.mark_all_dirty();
        Ok(())
    }

    fn selected_intensity_channels(&self) -> Vec<(u32, String)> {
        let manifest = self.reader.manifest();
        if self.annotations.measure_config.measure_all_channels {
            manifest
                .channels
                .iter()
                .enumerate()
                .map(|(i, c)| (i as u32, c.label.clone()))
                .collect()
        } else {
            let idx = self
                .state
                .active_channel
                .min(manifest.channels.len().saturating_sub(1));
            manifest
                .channels
                .get(idx)
                .map(|c| vec![(idx as u32, c.label.clone())])
                .unwrap_or_default()
        }
    }

    pub fn start_measure_active_roi(&mut self, over_t: bool) -> bool {
        let Some(active) = self.annotations.active_roi().cloned() else {
            return false;
        };
        let (label, source) = if let Some(id) = active.linked_saved_id {
            let name = self
                .annotations
                .rois()
                .and_then(|s| s.get_roi(id).ok().flatten())
                .map(|r| r.name)
                .unwrap_or_else(|| format!("ROI {id}"));
            (name, MeasureSourceRef::SavedRoi(id))
        } else {
            (
                format!("Active {}", active.shape.kind_name()),
                MeasureSourceRef::ActiveRoi,
            )
        };
        let tps = if over_t {
            (0..self.state.timepoint_count).collect()
        } else {
            vec![self.displayed_timepoint()]
        };
        let sp = self.reader.manifest().effective_spacing_micrometers();
        let (unit_scale, unit_symbol) = self.physical_unit_scale_and_symbol();
        let pinned_t = if over_t { None } else { active.timepoint };
        let kind = MeasureJobKind::Rois {
            targets: vec![(label, source, active.shape, pinned_t)],
            intensity_channels: self.selected_intensity_channels(),
            timepoints: tps,
        };
        self.annotations.start_measure_job(
            Arc::clone(&self.reader),
            kind,
            sp,
            unit_scale,
            unit_symbol,
        )
    }

    pub fn start_measure_all_rois(&mut self, over_t: bool, visible_only: bool) -> bool {
        let rois: Vec<RoiRecord> = self
            .annotations
            .roi_records()
            .into_iter()
            .filter(|r| !visible_only || r.visible)
            .collect();
        if rois.is_empty() {
            return false;
        }
        let targets = rois
            .into_iter()
            .map(|r| {
                (
                    r.name,
                    MeasureSourceRef::SavedRoi(r.id),
                    r.shape,
                    r.timepoint,
                )
            })
            .collect();
        let tps = if over_t {
            (0..self.state.timepoint_count).collect()
        } else {
            vec![self.displayed_timepoint()]
        };
        let sp = self.reader.manifest().effective_spacing_micrometers();
        let (unit_scale, unit_symbol) = self.physical_unit_scale_and_symbol();
        let kind = MeasureJobKind::Rois {
            targets,
            intensity_channels: self.selected_intensity_channels(),
            timepoints: tps,
        };
        self.annotations.start_measure_job(
            Arc::clone(&self.reader),
            kind,
            sp,
            unit_scale,
            unit_symbol,
        )
    }

    pub fn start_measure_seg_labels(&mut self, all_labels: bool, over_t: bool) -> bool {
        let Some(seg_ch) = self.annotations.active_seg_channel else {
            return false;
        };
        let Some(seg_db_path) = self.annotations.seg_db_path() else {
            return false;
        };
        let labels = self
            .annotations
            .seg()
            .and_then(|s| s.list_labels(seg_ch).ok())
            .unwrap_or_default();
        let target_labels = if all_labels {
            None
        } else {
            let mut s = HashSet::new();
            s.insert(self.annotations.active_label_id);
            Some(s)
        };
        let label_names: Vec<(u16, String)> =
            labels.into_iter().map(|l| (l.label_id, l.name)).collect();
        let tps = if over_t {
            (0..self.state.timepoint_count).collect()
        } else {
            vec![self.displayed_timepoint()]
        };
        let sp = self.reader.manifest().effective_spacing_micrometers();
        let (unit_scale, unit_symbol) = self.physical_unit_scale_and_symbol();
        let kind = MeasureJobKind::SegLabels {
            seg_db_path,
            seg_channel_id: seg_ch,
            target_labels,
            label_names,
            intensity_channels: self.selected_intensity_channels(),
            timepoints: tps,
        };
        self.annotations.start_measure_job(
            Arc::clone(&self.reader),
            kind,
            sp,
            unit_scale,
            unit_symbol,
        )
    }

    pub fn request_active_line_profile(&mut self) -> bool {
        let Some(active) = self.annotations.active_roi() else {
            return false;
        };
        let RoiShape::Line {
            p0,
            p1,
            thickness_voxels,
        } = active.shape
        else {
            return false;
        };
        let manifest = self.reader.manifest();
        let channels: Vec<(u32, String, [f32; 3])> = manifest
            .channels
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                self.annotations.measure_config.measure_all_channels
                    || *i == self.state.active_channel
            })
            .map(|(i, c)| {
                let col = self
                    .state
                    .channels
                    .get(i)
                    .map(|a| a.color)
                    .unwrap_or([1.0, 1.0, 1.0]);
                (i as u32, c.label.clone(), col)
            })
            .collect();
        let (unit_scale, unit_symbol) = self.physical_unit_scale_and_symbol();
        let req = LiveProfileRequest {
            generation: 0,
            reader: Arc::clone(&self.reader),
            p0,
            p1,
            thickness_voxels,
            channels,
            t: self.displayed_timepoint(),
            spacing_um: manifest.effective_spacing_micrometers(),
            unit_scale,
            x_label: format!("Distance ({unit_symbol})"),
            title: format!(
                "Line Profile (t={} w={thickness_voxels}v)",
                self.displayed_timepoint() + 1
            ),
        };
        self.annotations.submit_live_profile(req);
        true
    }

    pub fn build_time_series_plot(&self, metric: PlotMetric) -> Option<PlotData> {
        let rows = &self.annotations.measure_results.rows;
        if rows.is_empty() {
            return None;
        }
        let target_source = self
            .annotations
            .measure_results
            .selected_row
            .and_then(|idx| rows.get(idx))
            .filter(|r| r.channel_name != "Summary")
            .map(|r| r.source.clone())
            .or_else(|| {
                rows.iter()
                    .rev()
                    .find(|r| r.channel_name != "Summary")
                    .map(|r| r.source.clone())
            })?;
        let dt = self.reader.manifest().time_step_seconds;
        let x_label = if dt.is_some() { "Time (s)" } else { "Frame" }.to_string();
        let mut by_ch: std::collections::BTreeMap<u32, std::collections::BTreeMap<u32, f64>> =
            std::collections::BTreeMap::new();
        for r in rows {
            if r.channel_name != "Summary" && r.source == target_source {
                by_ch
                    .entry(r.channel_idx)
                    .or_default()
                    .insert(r.timepoint, r.metric_value(metric));
            }
        }
        if by_ch.is_empty() {
            return None;
        }
        let min_t = by_ch
            .values()
            .filter_map(|m| m.keys().next().copied())
            .min()?;
        let max_t = by_ch
            .values()
            .filter_map(|m| m.keys().next_back().copied())
            .max()?;
        if min_t > max_t {
            return None;
        }
        let all_tps: Vec<u32> = (min_t..=max_t).collect();
        let xs: Vec<f64> = all_tps
            .iter()
            .map(|t| dt.map_or(f64::from(*t + 1), |step| f64::from(*t) * step))
            .collect();
        let mut series = Vec::new();
        for (ch_idx, pts) in by_ch {
            let ys: Vec<f64> = all_tps
                .iter()
                .map(|t| pts.get(t).copied().unwrap_or(f64::NAN))
                .collect();
            let name = self
                .reader
                .manifest()
                .channels
                .get(ch_idx as usize)
                .map(|c| c.label.clone())
                .unwrap_or_else(|| format!("Ch {}", ch_idx + 1));
            let color_srgb = self
                .state
                .channels
                .get(ch_idx as usize)
                .map(|c| c.color)
                .unwrap_or([1.0, 1.0, 1.0]);
            series.push(PlotChannelSeries {
                channel_idx: ch_idx,
                name,
                color_srgb,
                xs: xs.clone(),
                ys,
            });
        }
        Some(PlotData {
            title: format!("Time Series: {}", metric.label()),
            x_label,
            is_time_series: true,
            line_p0: None,
            line_p1: None,
            series,
            timepoints: all_tps,
        })
    }

    pub fn poll_pending_measure_job(&mut self) -> bool {
        let mut changed = false;
        if self.annotations.poll_measure_job().is_some() {
            changed = true;
        }
        if self.annotations.poll_live_profile().is_some() {
            changed = true;
        }
        changed
    }
}
