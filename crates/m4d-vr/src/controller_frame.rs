use crate::{
    ActiveVr, FOVEATION_STRONG_OVERSCAN, FOVEATION_STRONG_STRENGTH, FRAME_FLAG_FOVEATED,
    FRAME_FLAG_KEYFRAME, FRAME_FLAG_PASSTHROUGH, FoveationMode, StereoFramePacket,
    StereoFrameRequest, VrAuthoringOutcome, VrPoseSnapshot, VrPreferences, VrSessionState,
    VrTickOutcome, project_head_forward_ndc,
};
use glam::{DQuat, DVec3};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::{StereoResidencyInput, ViewerSession};
use std::time::{Duration, Instant};

pub(crate) struct StereoDispatchContext<'a> {
    pub gpu: &'a GpuContext,
    pub session: &'a mut ViewerSession,
    pub renderer: &'a mut VolumeRenderer,
    pub pose: &'a VrPoseSnapshot,
    pub head_rot: DQuat,
    pub prefs: VrPreferences,
    pub authoring_outcome: &'a VrAuthoringOutcome,
    pub motion_active: bool,
    pub now: Instant,
    pub status_changed: bool,
}

pub(crate) fn render_and_send_stereo(
    act: &mut ActiveVr,
    ctx: StereoDispatchContext<'_>,
) -> VrTickOutcome {
    let StereoDispatchContext {
        gpu,
        session,
        renderer,
        pose,
        head_rot,
        prefs,
        authoring_outcome,
        motion_active,
        now,
        mut status_changed,
    } = ctx;

    let Some(rig) = act.rig.as_ref() else {
        return VrTickOutcome {
            status_changed,
            return_to_desktop_requested: false,
            needs_settle: false,
        };
    };

    if !act.backend.can_send_stereo(now) {
        return VrTickOutcome {
            status_changed,
            return_to_desktop_requested: false,
            needs_settle: act.stereo.needs_settle_redraw(now),
        };
    }

    let (fov_strength, fov_overscan) = match prefs.foveation {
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

    let prev_t = session.state().timepoint;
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
    if session.state().timepoint != prev_t {
        act.authoring.cancel_all(session);
        act.menu.mark_dirty();
    }
    if res_report.seg_job_completed {
        act.menu.mark_dirty();
    }
    act.last_volume_lod = res_report.volume_lod;

    if !res_report.has_published && act.sent_published_in_session {
        return VrTickOutcome {
            status_changed,
            return_to_desktop_requested: false,
            needs_settle: res_report.has_pending_work || act.stereo.needs_settle_redraw(now),
        };
    }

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
        let room_light = crate::input::detached_room_light_dir(vparams.lighting.direction_view);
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
    let (track_lines, mut track_spheres) = session.annotations().build_track_geometry(
        res_report.displayed_timepoint,
        session.pulse_phase_secs(now),
    );
    let mut extra_lines = session.overlay_lines_for_3d(res_report.displayed_timepoint);
    extra_lines.extend(track_lines);
    let head_fwd_ds = rig
        .room_dir_to_dataset(head_rot * DVec3::NEG_Z)
        .normalize_or(DVec3::NEG_Z);
    let right_hand = &pose.hands[1];
    let right_grip = right_hand.connected && right_hand.button(crate::BTN_GRIP);
    let tip_ds = right_hand
        .connected
        .then(|| rig.room_to_dataset(crate::grip_contact_point(right_hand)))
        .filter(|p| p.is_finite());
    let roi_overlay_opts = crate::authoring_roi::VrRoiOverlayOptions {
        right_grip,
        slice_mode: act.slice.mode(),
        tip_ds,
        active_tool: session.state().active_tool,
        is_drawing_roi: act.authoring.is_drawing_roi(),
        active_drag_ring: act.authoring.active_drag_ring(),
        hovered_ring: act.authoring.hovered_roi_ring(),
    };
    let (roi_guide_lines, roi_handle_spheres) =
        crate::authoring_roi::build_vr_roi_handles_and_guides(
            session,
            rig,
            res_report.displayed_timepoint,
            head_fwd_ds,
            act.authoring.pending_p0(),
            &roi_overlay_opts,
        );
    extra_lines.extend(roi_guide_lines);
    track_spheres.extend(roi_handle_spheres);

    let prev_backend = act.stereo.active_backend();
    let prev_eye_size = act.stereo.active_eye_size();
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
            act.reset_interaction_state(session, now);
            act.backend.release_stereo_seq(frame_seq);
            act.backend.request_idr();
            act.stereo.force_idr();
            act.state = VrSessionState::Fault(err.to_string());
            return VrTickOutcome {
                status_changed: true,
                return_to_desktop_requested: false,
                needs_settle: false,
            };
        }
    };
    if act.stereo.active_backend() != prev_backend || act.stereo.active_eye_size() != prev_eye_size
    {
        status_changed = true;
    }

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
    if act.backend.send_stereo_frame(packet) {
        if res_report.has_published {
            act.sent_published_in_session = true;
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
    } else {
        act.backend.release_stereo_seq(frame_seq);
        act.backend.request_idr();
        act.stereo.force_idr();
    }
    VrTickOutcome {
        status_changed,
        return_to_desktop_requested: false,
        needs_settle: act.stereo.needs_settle_redraw(now),
    }
}
