use crate::app::{AppUi, SidebarTab};
use glam::DVec3;
use m4d_viewer::{ChannelSelection, PanelKind, SegTool, TrackTool, ViewerCommand};
use std::time::Instant;

impl AppUi {
    pub(crate) fn handle_keyboard(&mut self, ctx: &egui::Context, now: Instant, dt: f64) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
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
            digit_pressed,
            move_xyz,
            roll_dir,
        ) = ctx.input(|i| {
            let cmd = i.modifiers.command || i.modifiers.ctrl;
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
                cmd && z && !i.modifiers.shift,
                (cmd && z && i.modifiers.shift) || (cmd && y),
                digit,
                if cmd {
                    DVec3::ZERO
                } else {
                    DVec3::new(mx, my, mz)
                },
                roll,
            )
        });

        if esc {
            if session.annotations().has_active_seg_stroke() {
                let _ = session.annotations_mut().finish_seg_stroke(true);
                session.mark_all_dirty();
            }
            session.annotations_mut().seg_tool = SegTool::Hand;
            session.annotations_mut().track_tool = TrackTool::Hand;
            if session
                .annotations_mut()
                .drag_track_override
                .take()
                .is_some()
            {
                session.mark_all_dirty();
            }
            if session.state().focus_roi.editing {
                session.dispatch(ViewerCommand::SetFocusRoiEditing(false));
            }
        }
        let stroke_active = session.annotations().has_active_seg_stroke();
        if enter
            && !stroke_active
            && session.state().focus_roi.editing
            && session.state().focus_roi.has_box
        {
            session.dispatch(ViewerCommand::SetFocusRoiActive(true));
        }
        if !stroke_active
            && let Some(d) = digit_pressed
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
        if !stroke_active {
            if undo {
                match session.state().selection {
                    ChannelSelection::Tracks(_) => {
                        if let Some(tracks) = session.annotations_mut().tracks_mut()
                            && tracks.undo().unwrap_or(false)
                        {
                            session.mark_all_dirty();
                        }
                    }
                    _ => {
                        if session.annotations_mut().undo_seg().unwrap_or(false) {
                            session.mark_all_dirty();
                        }
                    }
                }
            } else if redo {
                match session.state().selection {
                    ChannelSelection::Tracks(_) => {
                        if let Some(tracks) = session.annotations_mut().tracks_mut()
                            && tracks.redo().unwrap_or(false)
                        {
                            session.mark_all_dirty();
                        }
                    }
                    _ => {
                        if session.annotations_mut().redo_seg().unwrap_or(false) {
                            session.mark_all_dirty();
                        }
                    }
                }
            } else if space {
                session.toggle_playback(now);
            } else if left {
                session.dispatch(ViewerCommand::StepTimepoint(-1));
            } else if right {
                session.dispatch(ViewerCommand::StepTimepoint(1));
            } else if pg_up || pg_dn {
                let delta = if pg_up { -1i32 } else { 1i32 };
                match session.state().selection {
                    ChannelSelection::Segmentation(ch_id) => {
                        if let Some(seg) = session.annotations().seg()
                            && let Ok(labels) = seg.list_labels(ch_id)
                            && !labels.is_empty()
                        {
                            let cur = session.annotations().active_label_id;
                            let pos = labels.iter().position(|l| l.label_id == cur).unwrap_or(0);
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
                            let next = (pos as i32 + delta).rem_euclid(list.len() as i32) as usize;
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
            if active_panel == PanelKind::Volume3D {
                session.dispatch(ViewerCommand::MoveCameraLocal {
                    local_xyz: move_xyz,
                    dt,
                });
            } else {
                session.dispatch(ViewerCommand::MoveSliceLocal {
                    kind: active_panel,
                    local_xyz: move_xyz,
                    dt,
                });
            }
            continuous = true;
        }
        if roll_dir.abs() > 0.0 && active_panel == PanelKind::Volume3D {
            session.dispatch(ViewerCommand::Roll3D(
                roll_dir * std::f64::consts::FRAC_PI_2 * dt,
            ));
            continuous = true;
        }
        continuous
    }
}
