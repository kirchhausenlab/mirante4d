use crate::app::{AppUi, SidebarTab};
use glam::DVec3;
use m4d_annotations::RoiShape;
use m4d_viewer::{ActiveTool, ChannelSelection, PanelKind, ViewerCommand};
use std::time::Instant;

impl AppUi {
    pub(crate) fn handle_keyboard(&mut self, ctx: &egui::Context, now: Instant, dt: f64) -> bool {
        if self.session.is_none() {
            return false;
        }
        if ctx.egui_wants_keyboard_input() {
            return false;
        }
        let mut continuous = false;

        let (
            space,
            left,
            right,
            pg_up,
            pg_dn,
            esc,
            enter,
            undo,
            redo,
            key_t,
            key_m,
            key_k,
            digit_pressed,
            move_xyz,
            shift_held,
            roll_dir,
            secondary_down,
        ) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
            let alt = i.modifiers.alt;
            let shift = i.modifiers.shift;
            let plain = !cmd && !alt && !shift;
            let z = i.key_pressed(egui::Key::Z);
            let y = i.key_pressed(egui::Key::Y);
            let digits = [
                egui::Key::Num1,
                egui::Key::Num2,
                egui::Key::Num3,
                egui::Key::Num4,
                egui::Key::Num5,
                egui::Key::Num6,
                egui::Key::Num7,
                egui::Key::Num8,
            ];
            let digit = digits.iter().position(|&k| i.key_pressed(k));
            let mx = (if i.key_down(egui::Key::D) { 1.0 } else { 0.0 })
                - (if i.key_down(egui::Key::A) { 1.0 } else { 0.0 });
            let my = (if i.key_down(egui::Key::E) { 1.0 } else { 0.0 })
                - (if i.key_down(egui::Key::Q) { 1.0 } else { 0.0 });
            let mz = (if i.key_down(egui::Key::W) { 1.0 } else { 0.0 })
                - (if i.key_down(egui::Key::S) { 1.0 } else { 0.0 });
            let roll: f64 = if !cmd {
                (if i.key_down(egui::Key::Z) { 1.0 } else { 0.0 })
                    - (if i.key_down(egui::Key::C) { 1.0 } else { 0.0 })
            } else {
                0.0
            };
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::PageDown),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter),
                cmd && z && !shift,
                (cmd && z && shift) || (cmd && y),
                plain && i.key_pressed(egui::Key::T),
                plain && i.key_pressed(egui::Key::M),
                plain && i.key_pressed(egui::Key::K),
                digit,
                if cmd {
                    DVec3::ZERO
                } else {
                    DVec3::new(mx, my, mz)
                },
                shift,
                roll,
                i.pointer.secondary_down(),
            )
        });

        let mut open_profile = false;
        let mut active_drag_or_stroke = self.is_active_drag_or_stroke();
        {
            let Some(session) = self.session.as_mut() else {
                return false;
            };
            if esc {
                let mut stage1_canceled = false;
                if self.roi_interact.cancel_all(session) {
                    stage1_canceled = true;
                }
                if session.annotations().has_active_seg_stroke() {
                    let _ = session.annotations_mut().finish_seg_stroke(true);
                    session.mark_all_dirty();
                    stage1_canceled = true;
                }
                if session
                    .annotations_mut()
                    .drag_track_override
                    .take()
                    .is_some()
                {
                    session.mark_all_dirty();
                    stage1_canceled = true;
                }
                if session.state().focus_roi.draft_bounds.is_some() {
                    session.dispatch(ViewerCommand::CancelFocusRoiDraft);
                    stage1_canceled = true;
                }
                if stage1_canceled {
                    if secondary_down {
                        self.roi_interact.esc_canceled_secondary = true;
                    }
                } else if !self.modals.dismiss_non_blocking_on_escape() {
                    if session.state().active_tool != ActiveTool::Hand {
                        session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
                    } else if session.annotations().active_roi().is_some() {
                        session.annotations_mut().dismiss_active_roi();
                        session.mark_all_dirty();
                    }
                }
                active_drag_or_stroke = self.roi_interact.is_dragging()
                    || session.annotations().has_active_seg_stroke()
                    || session.annotations().drag_track_override.is_some();
            }
            if active_drag_or_stroke {
                return false;
            }
            if enter
                && session.state().active_tool == ActiveTool::FocusBox
                && session.state().focus_roi.has_box
            {
                session.dispatch(ViewerCommand::SetFocusRoiActive(true));
            }
            if let Some(d) = digit_pressed
                && d < session.state().channels.len()
            {
                session.dispatch(ViewerCommand::SelectChannel(d));
                if self.sidebar_tab == SidebarTab::Render
                    && session.state().focus_roi.draft_bounds.is_some()
                {
                    session.dispatch(ViewerCommand::CommitFocusRoiBounds);
                }
                self.sidebar_tab = SidebarTab::Dynamic;
            }
            if undo {
                match session.annotations_mut().undo_any() {
                    Ok(true) => session.mark_all_dirty(),
                    Ok(false) => {}
                    Err(err) => self.status_error = Some(err.to_string()),
                }
            } else if redo {
                match session.annotations_mut().redo_any() {
                    Ok(true) => session.mark_all_dirty(),
                    Ok(false) => {}
                    Err(err) => self.status_error = Some(err.to_string()),
                }
            } else if key_t {
                if session.annotations().active_roi().is_some() {
                    match session.annotations_mut().add_active_roi_to_manager() {
                        Ok(Some(_)) => {
                            self.roi_manager_open = true;
                            session.mark_all_dirty();
                        }
                        Ok(None) => {}
                        Err(err) => self.status_error = Some(err.to_string()),
                    }
                }
            } else if key_m {
                let has_active_roi = session.annotations().active_roi().is_some();
                let active_tool = session.state().active_tool;
                let is_seg = matches!(session.state().selection, ChannelSelection::Segmentation(_));
                let has_saved = !session.annotations().roi_records().is_empty();
                let started = if has_active_roi {
                    session.start_measure_active_roi(false)
                } else if is_seg && !matches!(active_tool, ActiveTool::Roi(_)) {
                    session.start_measure_seg_labels(false, false)
                } else if has_saved {
                    session.start_measure_all_rois(false, true)
                } else {
                    session.start_measure_seg_labels(false, false)
                };
                if started {
                    self.roi_results_open = true;
                    self.needs_repaint = true;
                }
            } else if key_k {
                if matches!(
                    session.annotations().active_roi().map(|a| a.shape),
                    Some(RoiShape::Line { .. })
                ) {
                    open_profile = true;
                }
            } else if space {
                session.toggle_playback(now);
            } else if left {
                session.dispatch(ViewerCommand::StepTimepoint(-1));
            } else if right {
                session.dispatch(ViewerCommand::StepTimepoint(1));
            } else if pg_up || pg_dn {
                let delta = if pg_up { -1i32 } else { 1i32 };
                let tool = session.state().active_tool;
                let sel = session.state().selection;
                let has_active_roi = session.annotations().active_roi().is_some();
                let has_saved_rois = !session.annotations().roi_records().is_empty();
                let cycle_rois = matches!(tool, ActiveTool::Roi(_))
                    || (!matches!(tool, ActiveTool::Seg(_) | ActiveTool::Track(_))
                        && (matches!(sel, ChannelSelection::Intensity(_))
                            || (has_active_roi && has_saved_rois)));
                if cycle_rois {
                    session.cycle_saved_roi(delta);
                } else {
                    match sel {
                        ChannelSelection::Segmentation(ch_id) => {
                            if let Some(seg) = session.annotations().seg()
                                && let Ok(labels) = seg.list_labels(ch_id)
                                && !labels.is_empty()
                            {
                                let cur = session.annotations().active_label_id;
                                let pos =
                                    labels.iter().position(|l| l.label_id == cur).unwrap_or(0);
                                let next =
                                    (pos as i32 + delta).rem_euclid(labels.len() as i32) as usize;
                                session.annotations_mut().active_label_id = labels[next].label_id;
                            }
                        }
                        ChannelSelection::Tracks(ch_id) => {
                            if let Some(tracks) = session.annotations().tracks()
                                && let Ok(list) = tracks.list_tracks(ch_id)
                                && !list.is_empty()
                            {
                                let cur = session.annotations().active_track_id;
                                let pos = cur
                                    .and_then(|id| list.iter().position(|t| t.id == id))
                                    .unwrap_or(0);
                                let next =
                                    (pos as i32 + delta).rem_euclid(list.len() as i32) as usize;
                                session.annotations_mut().active_track_id = Some(list[next].id);
                                session.mark_all_dirty();
                            }
                        }
                        ChannelSelection::Intensity(_) => {}
                    }
                }
            }

            let active_panel = session.state().active_panel;
            if move_xyz.length_squared() > 0.0 {
                let move_dt = if shift_held { dt * 4.0 } else { dt };
                if active_panel == PanelKind::Volume3D {
                    session.dispatch(ViewerCommand::MoveCameraLocal {
                        local_xyz: move_xyz,
                        dt: move_dt,
                    });
                } else {
                    session.dispatch(ViewerCommand::MoveSliceLocal {
                        kind: active_panel,
                        local_xyz: move_xyz,
                        dt: move_dt,
                    });
                }
                continuous = true;
            }
            if roll_dir.abs() > 0.0 {
                let rad = roll_dir * std::f64::consts::FRAC_PI_2 * dt;
                if active_panel == PanelKind::Volume3D {
                    session.dispatch(ViewerCommand::Roll3D(rad));
                } else {
                    session.dispatch(ViewerCommand::RollSlice {
                        kind: active_panel,
                        rad,
                    });
                }
                continuous = true;
            }
        }
        if open_profile {
            self.open_line_profile_window();
        }
        continuous
    }
}
