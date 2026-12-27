pub mod authoring;
mod authoring_hover;
pub mod authoring_roi;
mod authoring_roi_drag;
pub mod backend;
mod controller_frame;
pub mod input;
pub mod lan;
pub mod menu;
pub mod rig;
pub mod session;
pub mod slice;
pub mod stereo;

pub use authoring::{
    VrAuthoringOutcome, VrAuthoringState, VrAuthoringStepInput, is_shown_frame_synchronized,
};
pub use backend::{LanVrBackend, VrBackend, VrBackendEvent, VrClientCaps, VrPoseSnapshot};
pub use input::{
    InputStepArgs, SceneOverlayInput, VrInputRouter, active_annotation_color_srgb,
    build_scene_overlay,
};
pub use lan::pipeline::CreditPipeline;
pub use lan::protocol::{
    BTN_GRIP, BTN_MENU, BTN_PRIMARY, BTN_SECONDARY, BTN_THUMBSTICK, BTN_TRIGGER, CTRL_DISCONNECT,
    CTRL_SWITCH_AR, CTRL_SWITCH_VR, ClientMessage, ControllerSample, EyePoseFrustum,
    FRAME_FLAG_FOVEATED, FRAME_FLAG_KEYFRAME, FRAME_FLAG_PASSTHROUGH, IDR_REASON_AWAITING_KEY,
    IDR_REASON_CODEC_FALLBACK, IDR_REASON_DECODE_ERROR, IDR_REASON_WATCHDOG, IndicatorSphere,
    PoseInputData, SceneOverlayPacket, ServerMessage, StereoFramePacket,
};
pub use lan::server::{PairingInfo, WakeupCallback};
pub use menu::{
    KeyboardLayout, LaserHit, MenuQuadPose, VR_MENU_HEIGHT, VR_MENU_SIZE_M, VR_MENU_WIDTH,
    VirtualKeyboard, VrMenuSurface, compute_menu_quad_pose, intersect_laser_with_menu,
};
pub use rig::{
    DatasetRig, FOVEATION_STRONG_OVERSCAN, FOVEATION_STRONG_STRENGTH, GRIP_CONTACT_OFFSET_M,
    INITIAL_FIT_AHEAD_M, INITIAL_FIT_MAX_Y_M, INITIAL_FIT_MIN_Y_M, MIN_GRAB_SPAN_M, RigPose,
    grip_contact_point, hand_rotation, project_head_forward_ndc,
};
pub use session::{FoveationMode, VrCompression, VrPreferences, VrSessionState, VrStatus};
pub use slice::{VR_SLICE_ANTI_FLICKER_M, VR_SLICE_TEX_DIM, VrSliceMode, VrSliceRig};
pub use stereo::{StereoEncodedOutput, StereoFrameRequest, StereoPipeline};

use controller_frame::{StereoDispatchContext, render_and_send_stereo};
use glam::{DQuat, DVec3, Vec3};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::ViewerSession;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct VrMenuActions {
    pub prefs: VrPreferences,
    pub supports_ar: bool,
    pub slice_mode: VrSliceMode,
    pub place_slice: bool,
    pub reset_placement: bool,
    pub return_to_desktop: bool,
}

#[derive(Debug, Clone, Default)]
pub struct VrTickOutcome {
    pub status_changed: bool,
    pub return_to_desktop_requested: bool,
    pub needs_settle: bool,
}

pub(crate) struct ActiveVr {
    pub(crate) backend: Box<dyn VrBackend>,
    pub(crate) stereo: StereoPipeline,
    pub(crate) menu: VrMenuSurface,
    pub(crate) slice: VrSliceRig,
    pub(crate) input: VrInputRouter,
    pub(crate) authoring: VrAuthoringState,
    pub(crate) rig: Option<DatasetRig>,
    pub(crate) state: VrSessionState,
    pub(crate) latest_pose: Option<VrPoseSnapshot>,
    pub(crate) prev_left_menu_btn: bool,
    pub(crate) last_volume_lod: u32,
    pub(crate) frame_count: u64,
    pub(crate) fps_window_start: Instant,
    pub(crate) fps_window_frames: u32,
    pub(crate) fps: f32,
    pub(crate) client_supports_ar: bool,
    pub(crate) passthrough_active: bool,
    pub(crate) pending_passthrough_switch: Option<bool>,
    pub(crate) paired_generation: u32,
    pub(crate) sent_published_in_session: bool,
}

impl ActiveVr {
    pub(crate) fn reset_interaction_state(&mut self, session: &mut ViewerSession, now: Instant) {
        self.authoring.cancel_all(session);
        self.authoring.reset_input_state();
        if let Some(ref mut rig) = self.rig {
            rig.reset_interaction();
        }
        self.slice.stop_place_gesture();
        self.input.reset();
        self.menu.reset_input_state();
        self.prev_left_menu_btn = false;
        self.latest_pose = None;
        self.pending_passthrough_switch = None;
        self.fps = 0.0;
        self.fps_window_frames = 0;
        self.fps_window_start = now;
        self.sent_published_in_session = false;
    }
}

pub struct VrController {
    prefs: VrPreferences,
    active: Option<ActiveVr>,
}

impl Default for VrController {
    fn default() -> Self {
        Self::new(VrPreferences::default())
    }
}

impl VrController {
    pub fn new(prefs: VrPreferences) -> Self {
        Self {
            prefs,
            active: None,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn preferences(&self) -> VrPreferences {
        self.prefs
    }

    pub fn rig(&self) -> Option<&DatasetRig> {
        self.active.as_ref().and_then(|a| a.rig.as_ref())
    }

    pub fn menu_visible(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.menu.is_visible())
    }

    pub fn set_preferences(&mut self, mut prefs: VrPreferences) {
        let prev_pass = self.prefs.passthrough;
        if let Some(ref mut act) = self.active {
            if act.paired_generation != 0 && !act.client_supports_ar {
                prefs.passthrough = false;
            }
            self.prefs = prefs;
            act.stereo.set_preferences(prefs);
            act.menu.mark_dirty();
            if prefs.passthrough != prev_pass {
                let cmd = if prefs.passthrough {
                    CTRL_SWITCH_AR
                } else {
                    CTRL_SWITCH_VR
                };
                if (!prefs.passthrough || act.client_supports_ar) && act.backend.send_control(cmd) {
                    act.pending_passthrough_switch = Some(prefs.passthrough);
                }
            }
        } else {
            self.prefs = prefs;
        }
    }

    pub fn start_lan(
        &mut self,
        gpu: &GpuContext,
        port: u16,
        wakeup: Option<WakeupCallback>,
    ) -> Result<PairingInfo, String> {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
        self.start_lan_on(gpu, addr, wakeup)
    }

    pub fn start_lan_on(
        &mut self,
        gpu: &GpuContext,
        bind_addr: SocketAddr,
        wakeup: Option<WakeupCallback>,
    ) -> Result<PairingInfo, String> {
        self.stop(None);
        let backend = LanVrBackend::bind(bind_addr, wakeup)?;
        let pairing = backend
            .pairing_info()
            .cloned()
            .ok_or_else(|| "LAN backend missing pairing info".to_string())?;
        let stereo = StereoPipeline::new(gpu, self.prefs).map_err(|e| e.to_string())?;
        let menu = VrMenuSurface::new(gpu).map_err(|e| e.to_string())?;
        let slice = VrSliceRig::new(gpu).map_err(|e| e.to_string())?;
        self.active = Some(ActiveVr {
            backend: Box::new(backend),
            stereo,
            menu,
            slice,
            input: VrInputRouter::default(),
            authoring: VrAuthoringState::default(),
            rig: None,
            state: VrSessionState::Pairing,
            latest_pose: None,
            prev_left_menu_btn: false,
            last_volume_lod: 0,
            frame_count: 0,
            fps_window_start: Instant::now(),
            fps_window_frames: 0,
            fps: 0.0,
            client_supports_ar: false,
            passthrough_active: false,
            pending_passthrough_switch: None,
            paired_generation: 0,
            sent_published_in_session: false,
        });
        Ok(pairing)
    }

    pub fn start_with_backend(
        &mut self,
        gpu: &GpuContext,
        backend: Box<dyn VrBackend>,
    ) -> Result<(), String> {
        self.stop(None);
        let stereo = StereoPipeline::new(gpu, self.prefs).map_err(|e| e.to_string())?;
        let menu = VrMenuSurface::new(gpu).map_err(|e| e.to_string())?;
        let slice = VrSliceRig::new(gpu).map_err(|e| e.to_string())?;
        self.active = Some(ActiveVr {
            backend,
            stereo,
            menu,
            slice,
            input: VrInputRouter::default(),
            authoring: VrAuthoringState::default(),
            rig: None,
            state: VrSessionState::Pairing,
            latest_pose: None,
            prev_left_menu_btn: false,
            last_volume_lod: 0,
            frame_count: 0,
            fps_window_start: Instant::now(),
            fps_window_frames: 0,
            fps: 0.0,
            client_supports_ar: false,
            passthrough_active: false,
            pending_passthrough_switch: None,
            paired_generation: 0,
            sent_published_in_session: false,
        });
        Ok(())
    }

    pub fn stop(&mut self, session: Option<&mut ViewerSession>) {
        if let Some(mut act) = self.active.take() {
            if let Some(sess) = session {
                act.authoring.cancel_all(sess);
            }
            act.backend.send_control(CTRL_DISCONNECT);
        }
    }

    pub fn status(&self) -> VrStatus {
        let Some(ref act) = self.active else {
            return VrStatus::default();
        };
        VrStatus {
            state: act.state.clone(),
            pairing: act.backend.pairing_info().cloned(),
            encoder_backend: act.stereo.active_backend(),
            supports_ar: act.client_supports_ar,
            passthrough_active: act.passthrough_active,
            fps: act.fps,
            eye_size: act.stereo.active_eye_size(),
            frame_count: act.frame_count,
        }
    }

    pub fn tick(
        &mut self,
        gpu: &GpuContext,
        session: &mut ViewerSession,
        renderer: &mut VolumeRenderer,
        now: Instant,
    ) -> bool {
        self.tick_with_ui(gpu, session, renderer, now, |_ui, _sess, _actions| {})
            .status_changed
    }

    pub fn tick_with_ui<F>(
        &mut self,
        gpu: &GpuContext,
        session: &mut ViewerSession,
        renderer: &mut VolumeRenderer,
        now: Instant,
        mut draw_menu: F,
    ) -> VrTickOutcome
    where
        F: FnMut(&mut egui::Ui, &mut ViewerSession, &mut VrMenuActions),
    {
        let Some(ref mut act) = self.active else {
            return VrTickOutcome::default();
        };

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
                    if !caps.supports_ar && self.prefs.passthrough {
                        self.prefs.passthrough = false;
                        act.stereo.set_preferences(self.prefs);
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
                    if act.pending_passthrough_switch.is_none()
                        && self.prefs.passthrough != effective_ar
                    {
                        self.prefs.passthrough = effective_ar;
                        act.stereo.set_preferences(self.prefs);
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
                                act.passthrough_active = allow_ar;
                                if self.prefs.passthrough != allow_ar {
                                    self.prefs.passthrough = allow_ar;
                                    act.stereo.set_preferences(self.prefs);
                                }
                                act.menu.mark_dirty();
                                status_changed = true;
                            } else {
                                act.reset_interaction_state(session, now);
                                act.state = VrSessionState::Active;
                                act.passthrough_active = allow_ar;
                                if self.prefs.passthrough != allow_ar {
                                    self.prefs.passthrough = allow_ar;
                                    act.stereo.set_preferences(self.prefs);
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
                    if reason == IDR_REASON_CODEC_FALLBACK && act.stereo.fallback_active_codec() {
                        status_changed = true;
                    }
                    act.stereo.force_idr();
                }
            }
        }

        if matches!(
            act.state,
            VrSessionState::Suspended | VrSessionState::Fault(_)
        ) {
            return VrTickOutcome {
                status_changed,
                return_to_desktop_requested: false,
                needs_settle: false,
            };
        }

        let Some(pose) = act.latest_pose.clone() else {
            return VrTickOutcome {
                status_changed,
                return_to_desktop_requested: false,
                needs_settle: false,
            };
        };

        let rig = act
            .rig
            .get_or_insert_with(|| DatasetRig::new(session.manifest()));

        let left_menu_btn = pose.hands[0].connected && pose.hands[0].button(BTN_MENU);
        if left_menu_btn && !act.prev_left_menu_btn {
            act.menu.toggle_visible();
        }
        act.prev_left_menu_btn = left_menu_btn;

        let head_pos_f32 = Vec3::from_array(pose.head_pos);
        let head_pos = DVec3::new(
            f64::from(pose.head_pos[0]),
            f64::from(pose.head_pos[1]),
            f64::from(pose.head_pos[2]),
        );
        let head_rot = DQuat::from_xyzw(
            f64::from(pose.head_rot[0]),
            f64::from(pose.head_rot[1]),
            f64::from(pose.head_rot[2]),
            f64::from(pose.head_rot[3]),
        );
        let head_rot = if head_rot.length_squared() > 1e-12 {
            head_rot.normalize()
        } else {
            DQuat::IDENTITY
        };

        let menu_quad = if act.menu.is_visible() && pose.hands[0].connected {
            Some(compute_menu_quad_pose(&pose.hands[0], head_pos_f32))
        } else {
            None
        };
        let laser_origin = pose.hands[1].aim_position();
        let laser_dir = pose.hands[1].aim_rotation() * Vec3::NEG_Z;
        let laser_hit = if pose.hands[1].connected
            && let Some(ref quad) = menu_quad
        {
            intersect_laser_with_menu(laser_origin, laser_dir, quad)
        } else {
            None
        };

        let pointing_at_menu = laser_hit.is_some();
        let prev_placement_seq = rig.placement_seq();
        let _rig_moved = rig.update(
            head_pos,
            head_rot,
            &pose.hands,
            pose.reference_reset_seq,
            !pointing_at_menu,
        );
        let grabbing = rig.is_grabbing();
        let menu_laser_hit = if grabbing { None } else { laser_hit };
        let menu_pointing = menu_laser_hit.is_some();

        if session.poll_pending_measure_job() {
            act.menu.mark_dirty();
        }
        let mut actions = VrMenuActions {
            prefs: self.prefs,
            supports_ar: act.client_supports_ar,
            slice_mode: act.slice.mode(),
            place_slice: false,
            reset_placement: false,
            return_to_desktop: false,
        };
        if act.menu.is_visible() {
            if act.backend.can_send_menu(now) {
                if let Ok(Some(zstd_rgba8)) =
                    act.menu
                        .step_and_render(gpu, menu_laser_hit, &pose.hands[1], |ui| {
                            draw_menu(ui, session, &mut actions);
                        })
                    && let Some(menu_seq) = act.backend.acquire_menu_seq(now)
                {
                    let sz = act.menu.size();
                    if !act.backend.send_menu_texture(
                        menu_seq,
                        sz[0] as u16,
                        sz[1] as u16,
                        zstd_rgba8,
                    ) {
                        act.backend.release_menu_seq(menu_seq);
                        act.menu.force_reupload();
                    }
                }
            } else {
                act.menu
                    .step_input_only(gpu, menu_laser_hit, &pose.hands[1], |ui| {
                        draw_menu(ui, session, &mut actions);
                    });
            }
        }

        if actions.reset_placement {
            rig.fit_in_front_of_head(head_pos, head_rot);
        }
        if rig.placement_seq() != prev_placement_seq {
            act.authoring.cancel_active_preserving_pin(session);
        }
        if actions.slice_mode != act.slice.mode() {
            act.slice.set_mode(actions.slice_mode, rig);
            act.menu.mark_dirty();
        }
        if actions.place_slice {
            act.slice.begin_place_gesture(rig);
            act.menu.mark_dirty();
        }
        let was_placing = act.slice.is_placing();
        let slice_moved = act.slice.update_from_hand(
            &pose.hands[1],
            !menu_pointing && !grabbing && !act.authoring.is_editing(),
        );
        let slice_active = was_placing || act.slice.is_placing() || slice_moved;
        let head_fwd_ds = rig
            .room_dir_to_dataset(head_rot * DVec3::NEG_Z)
            .normalize_or(DVec3::NEG_Z);
        let vr_slice = match act.slice.mode() {
            VrSliceMode::SliceOnly | VrSliceMode::ClipAndSlice => {
                Some((act.slice.mode(), act.slice.to_slice_plane(rig)))
            }
            VrSliceMode::Off | VrSliceMode::ClipOnly => None,
        };
        let authoring_outcome = act.authoring.step(
            session,
            &VrAuthoringStepInput {
                rig,
                hands: &pose.hands,
                allow_authoring: !menu_pointing && !grabbing && !slice_active,
                shown_timepoint: act.backend.shown_timepoint(),
                shown_placement_seq: act.backend.shown_placement_seq(),
                volume_lod: act.last_volume_lod,
                rig_cancel_latched: rig.is_cancel_latched(),
                head_fwd_ds,
                vr_slice,
            },
        );
        let shortcuts_changed = act.input.step(&mut InputStepArgs {
            session,
            slice: &mut act.slice,
            right_hand: &pose.hands[1],
            allow_shortcuts: !menu_pointing
                && !grabbing
                && !slice_active
                && !authoring_outcome.is_active_stroke,
            now,
        });
        if authoring_outcome.mutated || shortcuts_changed {
            act.menu.mark_dirty();
        }
        let motion_active = grabbing || slice_moved;
        let mut new_prefs = actions.prefs;
        new_prefs.passthrough &= act.client_supports_ar;
        if new_prefs != self.prefs {
            let prev_pass = self.prefs.passthrough;
            self.prefs = new_prefs;
            act.stereo.set_preferences(new_prefs);
            act.menu.mark_dirty();
            if new_prefs.passthrough != prev_pass {
                let cmd = if new_prefs.passthrough {
                    CTRL_SWITCH_AR
                } else {
                    CTRL_SWITCH_VR
                };
                if act.backend.send_control(cmd) {
                    act.pending_passthrough_switch = Some(new_prefs.passthrough);
                }
            }
            status_changed = true;
        }
        if actions.return_to_desktop {
            act.authoring.cancel_all(session);
            return VrTickOutcome {
                status_changed: true,
                return_to_desktop_requested: true,
                needs_settle: false,
            };
        }

        let overlay = build_scene_overlay(&SceneOverlayInput {
            generation: act.backend.active_generation(),
            rig,
            pose: &pose,
            menu_quad: menu_quad.as_ref(),
            laser_hit,
            laser_origin,
            laser_dir,
            session,
        });
        act.backend.send_overlay(overlay);

        render_and_send_stereo(
            act,
            StereoDispatchContext {
                gpu,
                session,
                renderer,
                pose: &pose,
                head_rot,
                prefs: self.prefs,
                authoring_outcome: &authoring_outcome,
                motion_active,
                now,
                status_changed,
            },
        )
    }
}
