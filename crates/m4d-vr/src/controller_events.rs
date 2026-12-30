use crate::{ActiveVr, IDR_REASON_CODEC_FALLBACK, VrBackendEvent, VrPreferences, VrSessionState};
use m4d_viewer::ViewerSession;
use std::time::Instant;

pub(crate) fn process_backend_events(
    act: &mut ActiveVr,
    prefs: &mut VrPreferences,
    session: &mut ViewerSession,
    now: Instant,
) -> bool {
    let mut status_changed = false;
    let events = act.backend.poll(now);
    for ev in events {
        match ev {
            VrBackendEvent::Paired { generation, caps } => {
                act.reset_interaction_state(session, now);
                act.backend.reset_in_flight();
                act.paired_generation = generation;
                act.client_supports_ar = caps.supports_ar;
                act.passthrough_active = false;
                if !caps.supports_ar && prefs.passthrough {
                    prefs.passthrough = false;
                    act.stereo.set_preferences(*prefs);
                }
                act.stereo
                    .set_client_caps(caps.supports_h264, caps.supports_hevc);
                act.stereo.reset_hw_failures();
                act.state = VrSessionState::Connecting;
                act.menu.force_reupload();
                act.backend.request_idr();
                act.stereo.force_idr();
                status_changed = true;
            }
            VrBackendEvent::Disconnected { generation } => {
                if generation != 0
                    && act.paired_generation != 0
                    && generation != act.paired_generation
                {
                    continue;
                }
                act.reset_interaction_state(session, now);
                act.backend.reset_in_flight();
                act.paired_generation = 0;
                act.client_supports_ar = false;
                act.state = VrSessionState::Pairing;
                act.passthrough_active = false;
                status_changed = true;
            }
            VrBackendEvent::Pose(pose) => {
                if act.paired_generation != 0 && pose.generation != act.paired_generation {
                    continue;
                }
                if matches!(
                    act.state,
                    VrSessionState::Fault(_) | VrSessionState::Suspended
                ) {
                    continue;
                }
                if !pose.is_valid() {
                    continue;
                }
                if act.state != VrSessionState::Active {
                    act.state = VrSessionState::Active;
                    status_changed = true;
                }
                let effective_ar = pose.mode_ar && act.client_supports_ar;
                act.passthrough_active = effective_ar;
                if act.pending_passthrough_switch == Some(effective_ar) {
                    act.pending_passthrough_switch = None;
                }
                if act.pending_passthrough_switch.is_none() && prefs.passthrough != effective_ar {
                    prefs.passthrough = effective_ar;
                    act.stereo.set_preferences(*prefs);
                    act.menu.mark_dirty();
                    status_changed = true;
                }
                act.latest_pose = Some(*pose);
            }
            VrBackendEvent::SessionEvent { generation, kind } => {
                if act.paired_generation != 0 && generation != act.paired_generation {
                    continue;
                }
                if matches!(act.state, VrSessionState::Fault(_)) {
                    continue;
                }
                match kind {
                    1 | 2 => {
                        let allow_ar = kind == 2 && act.client_supports_ar;
                        if matches!(act.state, VrSessionState::Suspended) {
                            act.pending_passthrough_switch = None;
                            act.passthrough_active = allow_ar;
                            if prefs.passthrough != allow_ar {
                                prefs.passthrough = allow_ar;
                                act.stereo.set_preferences(*prefs);
                            }
                            act.menu.mark_dirty();
                            status_changed = true;
                        } else {
                            act.reset_interaction_state(session, now);
                            act.state = VrSessionState::Active;
                            act.passthrough_active = allow_ar;
                            if prefs.passthrough != allow_ar {
                                prefs.passthrough = allow_ar;
                                act.stereo.set_preferences(*prefs);
                            }
                            act.backend.reset_in_flight();
                            act.menu.force_reupload();
                            act.stereo.force_idr();
                            status_changed = true;
                        }
                    }
                    3 => {
                        act.reset_interaction_state(session, now);
                        if !matches!(act.state, VrSessionState::Fault(_)) {
                            act.state = VrSessionState::Suspended;
                        }
                        act.backend.reset_in_flight();
                        status_changed = true;
                    }
                    4 => {
                        if matches!(act.state, VrSessionState::Suspended) {
                            act.state = VrSessionState::Active;
                            act.sent_published_in_session = false;
                            act.fps = 0.0;
                            act.fps_window_frames = 0;
                            act.fps_window_start = now;
                            act.backend.reset_in_flight();
                            act.menu.force_reupload();
                            act.stereo.force_idr();
                            status_changed = true;
                        }
                    }
                    5 => {
                        act.reset_interaction_state(session, now);
                        act.state = VrSessionState::Connecting;
                        act.backend.reset_in_flight();
                        status_changed = true;
                    }
                    _ => {}
                }
            }
            VrBackendEvent::IdrRequested { reason } => {
                if matches!(
                    act.state,
                    VrSessionState::Fault(_) | VrSessionState::Suspended
                ) {
                    continue;
                }
                if reason == IDR_REASON_CODEC_FALLBACK && act.stereo.fallback_active_codec() {
                    status_changed = true;
                }
                act.stereo.force_idr();
            }
        }
    }
    status_changed
}
