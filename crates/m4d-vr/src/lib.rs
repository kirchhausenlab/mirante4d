pub mod authoring;
pub mod backend;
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
    FRAME_FLAG_FOVEATED, FRAME_FLAG_KEYFRAME, FRAME_FLAG_PASSTHROUGH, IndicatorSphere,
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

use glam::{DQuat, DVec3, Vec3};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::{StereoResidencyInput, ViewerSession};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct VrMenuActions {
    pub prefs: VrPreferences,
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

struct ActiveVr {
    backend: Box<dyn VrBackend>,
    stereo: StereoPipeline,
    menu: VrMenuSurface,
    slice: VrSliceRig,
    input: VrInputRouter,
    authoring: VrAuthoringState,
    rig: Option<DatasetRig>,
    state: VrSessionState,
    latest_pose: Option<VrPoseSnapshot>,
    prev_left_menu_btn: bool,
    last_volume_lod: u32,
    frame_count: u64,
    fps_window_start: Instant,
    fps_window_frames: u32,
    fps: f32,
    passthrough_active: bool,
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

    pub fn set_preferences(&mut self, prefs: VrPreferences) {
        let prev_pass = self.prefs.passthrough;
        self.prefs = prefs;
        if let Some(ref mut act) = self.active {
            act.stereo.set_preferences(prefs);
            act.menu.mark_dirty();
            if prefs.passthrough != prev_pass {
                let cmd = if prefs.passthrough {
                    CTRL_SWITCH_AR
                } else {
                    CTRL_SWITCH_VR
                };
                act.backend.send_control(cmd);
            }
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
        self.stop();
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
            passthrough_active: false,
        });
        Ok(pairing)
    }

    pub fn start_with_backend(
        &mut self,
        gpu: &GpuContext,
        backend: Box<dyn VrBackend>,
    ) -> Result<(), String> {
        self.stop();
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
            passthrough_active: false,
        });
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut act) = self.active.take() {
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
                VrBackendEvent::Paired { caps, .. } => {
                    act.stereo
                        .set_client_caps(caps.supports_h264, caps.supports_hevc);
                    act.state = VrSessionState::Connecting;
                    act.menu.force_reupload();
                    act.backend.request_idr();
                    act.stereo.force_idr();
                    status_changed = true;
                }
                VrBackendEvent::Disconnected { .. } => {
                    act.authoring.cancel_active(session);
                    act.state = VrSessionState::Pairing;
                    act.latest_pose = None;
                    act.passthrough_active = false;
                    status_changed = true;
                }
                VrBackendEvent::Pose(pose) => {
                    if act.state != VrSessionState::Active {
                        act.state = VrSessionState::Active;
                        status_changed = true;
                    }
                    act.passthrough_active = pose.mode_ar;
                    act.latest_pose = Some(*pose);
                }
                VrBackendEvent::SessionEvent { kind, .. } => match kind {
                    1 => {
                        act.state = VrSessionState::Active;
                        act.passthrough_active = false;
                        act.menu.force_reupload();
                        act.backend.request_idr();
                        act.stereo.force_idr();
                        status_changed = true;
                    }
                    2 => {
                        act.state = VrSessionState::Active;
                        act.passthrough_active = true;
                        act.menu.force_reupload();
                        act.backend.request_idr();
                        act.stereo.force_idr();
                        status_changed = true;
                    }
                    3 => {
                        act.state = VrSessionState::Suspended;
                        status_changed = true;
                    }
                    4 => {
                        act.state = VrSessionState::Active;
                        act.menu.force_reupload();
                        act.backend.request_idr();
                        act.stereo.force_idr();
                        status_changed = true;
                    }
                    5 => {
                        act.state = VrSessionState::Connecting;
                        act.latest_pose = None;
                        status_changed = true;
                    }
                    _ => {}
                },
                VrBackendEvent::IdrRequested => {
                    act.stereo.force_idr();
                }
            }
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
        let _rig_moved = rig.update(
            head_pos,
            head_rot,
            &pose.hands,
            pose.reference_reset_seq,
            !pointing_at_menu,
        );
        let motion_active = rig.is_grabbing();

        let mut actions = VrMenuActions {
            prefs: self.prefs,
            slice_mode: act.slice.mode(),
            place_slice: false,
            reset_placement: false,
            return_to_desktop: false,
        };
        if act.menu.is_visible()
            && act.backend.can_send_menu(now)
            && let Ok(Some(zstd_rgba8)) =
                act.menu
                    .step_and_render(gpu, laser_hit, &pose.hands[1], |ui| {
                        draw_menu(ui, session, &mut actions);
                    })
            && let Some(menu_seq) = act.backend.acquire_menu_seq(now)
        {
            let sz = act.menu.size();
            act.backend
                .send_menu_texture(menu_seq, sz[0] as u16, sz[1] as u16, zstd_rgba8);
        }

        if actions.reset_placement {
            rig.fit_in_front_of_head(head_pos, head_rot);
        }
        if actions.slice_mode != act.slice.mode() {
            act.slice.set_mode(actions.slice_mode, rig);
        }
        if actions.place_slice {
            act.slice.begin_place_gesture();
        }
        let slice_moved = act.slice.update_from_hand(
            &pose.hands[1],
            !pointing_at_menu && !rig.is_grabbing() && !act.authoring.is_editing(),
        );
        let authoring_outcome = act.authoring.step(
            session,
            &VrAuthoringStepInput {
                rig,
                hands: &pose.hands,
                allow_authoring: !pointing_at_menu && !rig.is_grabbing() && !act.slice.is_placing(),
                shown_timepoint: act.backend.shown_timepoint(),
                shown_placement_seq: act.backend.shown_placement_seq(),
                volume_lod: act.last_volume_lod,
            },
        );
        let shortcuts_changed = act.input.step(&mut InputStepArgs {
            session,
            slice: &mut act.slice,
            right_hand: &pose.hands[1],
            allow_shortcuts: !pointing_at_menu
                && !rig.is_grabbing()
                && !authoring_outcome.is_active_stroke,
            now,
        });
        if authoring_outcome.mutated || shortcuts_changed {
            act.menu.mark_dirty();
        }
        let motion_active = motion_active || slice_moved;
        if actions.prefs != self.prefs {
            let new_prefs = actions.prefs;
            let prev_pass = self.prefs.passthrough;
            self.prefs = new_prefs;
            act.stereo.set_preferences(new_prefs);
            if new_prefs.passthrough != prev_pass {
                act.backend.send_control(if new_prefs.passthrough {
                    CTRL_SWITCH_AR
                } else {
                    CTRL_SWITCH_VR
                });
            }
            status_changed = true;
        }
        if actions.return_to_desktop {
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

        if !act.backend.can_send_stereo(now) {
            return VrTickOutcome {
                status_changed,
                return_to_desktop_requested: false,
                needs_settle: act.stereo.needs_settle_redraw(now),
            };
        }

        let (fov_strength, fov_overscan) = match self.prefs.foveation {
            FoveationMode::Strong => (FOVEATION_STRONG_STRENGTH, FOVEATION_STRONG_OVERSCAN),
            FoveationMode::Off => (0.0, 1.0),
        };
        let fov_centers = [
            project_head_forward_ndc(head_rot, &pose.eyes[0], f64::from(fov_overscan)),
            project_head_forward_ndc(head_rot, &pose.eyes[1], f64::from(fov_overscan)),
        ];
        let eye_foveation = [
            m4d_render::FoveationParams {
                strength: fov_strength,
                center_ndc: fov_centers[0],
            },
            m4d_render::FoveationParams {
                strength: fov_strength,
                center_ndc: fov_centers[1],
            },
        ];

        let eye_size = act.stereo.desired_eye_size(motion_active, now);
        let eye_views = [
            rig.eye_to_camera_view(&pose.eyes[0], eye_size, f64::from(fov_overscan)),
            rig.eye_to_camera_view(&pose.eyes[1], eye_size, f64::from(fov_overscan)),
        ];

        let vr_slice_plane = if act.slice.mode().shows_slice_quad() {
            Some(act.slice.to_slice_plane(rig))
        } else {
            None
        };

        let res_report = session.step_stereo_residency(
            gpu,
            renderer,
            &StereoResidencyInput {
                eye_views: [&eye_views[0], &eye_views[1]],
                vr_slice_plane: vr_slice_plane.as_ref(),
                defer_tail_upload: motion_active,
                now,
                upload_budget: Duration::from_millis(3),
            },
        );
        act.last_volume_lod = res_report.volume_lod;

        let Some(frame_seq) = act.backend.acquire_stereo_seq(now) else {
            return VrTickOutcome {
                status_changed,
                return_to_desktop_requested: false,
                needs_settle: act.stereo.needs_settle_redraw(now),
            };
        };
        let force_idr = act.backend.take_pending_idr();
        let mut vparams = session.state().volume_params;
        vparams.clip = session.state().effective_3d_clip();
        vparams.focus_box = session.state().visible_focus_box();
        vparams.clip_plane = act.slice.clip_plane_world(rig);
        if vparams.lighting.tied_to_camera {
            let head_fwd_ds = rig.room_dir_to_dataset(head_rot * DVec3::NEG_Z);
            vparams.lighting.world_direction_override = Some([
                (-head_fwd_ds.x) as f32,
                (-head_fwd_ds.y) as f32,
                (-head_fwd_ds.z) as f32,
            ]);
        } else {
            let room_light = DVec3::new(0.25, 0.90, 0.35).normalize();
            let ds_light = rig.room_dir_to_dataset(room_light);
            vparams.lighting.world_direction_override =
                Some([ds_light.x as f32, ds_light.y as f32, ds_light.z as f32]);
        }

        let ch_count = session.state().channels.len() as u32;
        let mut slice_planes_3d = Vec::new();
        if let Some(sp) = vr_slice_plane {
            let slice_lod = res_report.slice_lod.unwrap_or(res_report.volume_lod);
            act.slice.render_slice_texture(
                gpu,
                renderer,
                &m4d_render::SliceRenderArgs {
                    manifest: session.manifest(),
                    plane: &sp,
                    lod: slice_lod,
                    channel_count: ch_count,
                    filtering: session.state().slice_filtering,
                    bg_srgb: [0.02, 0.025, 0.03],
                },
            );
            slice_planes_3d.push(act.slice.slice_plane_3d(sp));
        }
        let frame_tris_l = act.slice.build_frame_triangles(rig, &eye_views[0]);
        let frame_tris_r = act.slice.build_frame_triangles(rig, &eye_views[1]);
        let (track_lines, track_spheres) = session.annotations().build_track_geometry(
            res_report.displayed_timepoint,
            session.pulse_phase_secs(now),
        );
        let mut extra_lines = session.overlay_lines_for_3d();
        extra_lines.extend(track_lines);

        let encoded = match act.stereo.render_and_encode(
            gpu,
            renderer,
            &StereoFrameRequest {
                manifest: session.manifest(),
                eye_views: [&eye_views[0], &eye_views[1]],
                eye_foveation,
                lod: res_report.volume_lod,
                channel_count: ch_count,
                params: &vparams,
                extra_lines: &extra_lines,
                eye_opaque_triangles: [&frame_tris_l, &frame_tris_r],
                track_spheres: &track_spheres,
                slice_planes_3d: &slice_planes_3d,
                hover: authoring_outcome.hover.as_ref(),
                passthrough: act.passthrough_active,
                force_idr,
                motion_active,
                now,
            },
        ) {
            Ok(enc) => enc,
            Err(err) => {
                act.backend.release_stereo_seq(frame_seq);
                act.state = VrSessionState::Fault(err.to_string());
                return VrTickOutcome {
                    status_changed: true,
                    return_to_desktop_requested: false,
                    needs_settle: false,
                };
            }
        };

        let mut flags = 0u8;
        if encoded.is_keyframe {
            flags |= FRAME_FLAG_KEYFRAME;
        }
        if act.passthrough_active {
            flags |= FRAME_FLAG_PASSTHROUGH;
        }
        if fov_strength > 0.001 {
            flags |= FRAME_FLAG_FOVEATED;
        }
        let packet = StereoFramePacket {
            generation: act.backend.active_generation(),
            frame_seq,
            timepoint: res_report.displayed_timepoint,
            placement_seq: rig.placement_seq(),
            codec: encoded.codec_tag,
            flags,
            eye_width: encoded.eye_width as u16,
            eye_height: encoded.eye_height as u16,
            foveation_strength: fov_strength,
            foveation_overscan: fov_overscan,
            foveation_centers: fov_centers,
            source_eyes: pose.eyes,
            video_payload: encoded.video_payload,
            alpha_payload: encoded.alpha_payload,
        };
        if !act.backend.send_stereo_frame(packet) {
            act.backend.release_stereo_seq(frame_seq);
        }
        act.frame_count += 1;
        act.fps_window_frames += 1;
        let dt = now
            .saturating_duration_since(act.fps_window_start)
            .as_secs_f32();
        if dt >= 0.5 {
            act.fps = (act.fps_window_frames as f32) / dt;
            act.fps_window_frames = 0;
            act.fps_window_start = now;
            status_changed = true;
        }
        VrTickOutcome {
            status_changed,
            return_to_desktop_requested: false,
            needs_settle: act.stereo.needs_settle_redraw(now),
        }
    }
}
