use m4d_render::GpuContext;
use std::sync::OnceLock;

static SHARED_GPU: OnceLock<GpuContext> = OnceLock::new();

fn shared_gpu() -> &'static GpuContext {
    SHARED_GPU.get_or_init(|| GpuContext::new_headless().expect("headless GPU"))
}
use glam::{DQuat, DVec3, Vec3};
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_video_enc::LosslessEncoder;
use m4d_viewer::{
    ActiveTool, ChannelSelection, MemoryBudgets, SegToolKind, TrackToolKind, ViewerCommand,
    ViewerSession,
};
use m4d_vr::{
    BTN_GRIP, BTN_PRIMARY, BTN_SECONDARY, BTN_TRIGGER, ControllerSample, DatasetRig,
    EyePoseFrustum, GRIP_CONTACT_OFFSET_M, INITIAL_FIT_AHEAD_M, INITIAL_FIT_MAX_Y_M,
    INITIAL_FIT_MIN_Y_M, InputStepArgs, KeyboardLayout, SceneOverlayInput, VR_MENU_HEIGHT,
    VR_MENU_WIDTH, VR_SLICE_ANTI_FLICKER_M, VrAuthoringState, VrAuthoringStepInput, VrInputRouter,
    VrMenuSurface, VrPoseSnapshot, VrSliceMode, VrSliceRig, build_scene_overlay,
    compute_menu_quad_pose, grip_contact_point, intersect_laser_with_menu,
    is_shown_frame_synchronized,
};
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn make_hand(pos: DVec3, rot: DQuat, buttons: u16) -> ControllerSample {
    ControllerSample {
        connected: true,
        grip_pos: [pos.x as f32, pos.y as f32, pos.z as f32],
        grip_rot: [rot.x as f32, rot.y as f32, rot.z as f32, rot.w as f32],
        aim_pos: [pos.x as f32, pos.y as f32, pos.z as f32],
        aim_rot: [rot.x as f32, rot.y as f32, rot.z as f32, rot.w as f32],
        trigger: if (buttons & BTN_TRIGGER) != 0 {
            1.0
        } else {
            0.0
        },
        grip: if (buttons & BTN_GRIP) != 0 { 1.0 } else { 0.0 },
        thumbstick: [0.0, 0.0],
        buttons,
    }
}

fn hand_with_tip_at(tip_room: DVec3, buttons: u16, thumbstick: [f32; 2]) -> ControllerSample {
    let grip_pos = tip_room - GRIP_CONTACT_OFFSET_M;
    ControllerSample {
        connected: true,
        grip_pos: [grip_pos.x as f32, grip_pos.y as f32, grip_pos.z as f32],
        grip_rot: [0.0, 0.0, 0.0, 1.0],
        aim_pos: [grip_pos.x as f32, grip_pos.y as f32, grip_pos.z as f32],
        aim_rot: [0.0, 0.0, 0.0, 1.0],
        trigger: if (buttons & BTN_TRIGGER) != 0 {
            1.0
        } else {
            0.0
        },
        grip: if (buttons & BTN_GRIP) != 0 { 1.0 } else { 0.0 },
        thumbstick,
        buttons,
    }
}

fn dataset_to_room(rig: &DatasetRig, world_um: DVec3) -> DVec3 {
    let rel = (world_um - rig.dataset_center_um()) * rig.pose().meters_per_um;
    rig.pose().center_room + rig.pose().rotation * rel
}

#[test]
fn vr_rig_grab_twist_cancel_offscreen_menu_laser_keyboard_and_slice_gestures() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut rig = DatasetRig::new(session.manifest());
    let head_pos = DVec3::new(0.0, 1.65, 0.0);
    let head_rot = DQuat::IDENTITY;
    let idle = [ControllerSample::default(); 2];
    assert!(rig.update(head_pos, head_rot, &idle, 0, true));

    let p0 = rig.pose();
    assert!((p0.center_room.z - (-INITIAL_FIT_AHEAD_M)).abs() < 1e-4);
    assert!(p0.center_room.y >= INITIAL_FIT_MIN_Y_M && p0.center_room.y <= INITIAL_FIT_MAX_Y_M);

    let h_start = [
        make_hand(DVec3::new(-0.15, 1.30, -0.45), DQuat::IDENTITY, BTN_TRIGGER),
        make_hand(DVec3::new(0.15, 1.30, -0.45), DQuat::IDENTITY, BTN_TRIGGER),
    ];
    let anchor_ds = rig
        .room_to_dataset((grip_contact_point(&h_start[0]) + grip_contact_point(&h_start[1])) * 0.5);
    rig.update(head_pos, head_rot, &h_start, 0, true);
    assert!(rig.is_grabbing());

    let l_wide = DVec3::new(-0.30, 1.40, -0.40);
    let r_wide = DVec3::new(0.30, 1.40, -0.40);
    let h_scaled = [
        make_hand(l_wide, DQuat::IDENTITY, BTN_TRIGGER),
        make_hand(r_wide, DQuat::IDENTITY, BTN_TRIGGER),
    ];
    assert!(rig.update(head_pos, head_rot, &h_scaled, 0, true));
    assert!((rig.pose().meters_per_um / p0.meters_per_um - 2.0).abs() < 1e-3);
    let mid_scaled = (grip_contact_point(&h_scaled[0]) + grip_contact_point(&h_scaled[1])) * 0.5;
    assert!((rig.room_to_dataset(mid_scaled) - anchor_ds).length() < 1e-3);

    let mut prev_dir = rig.pose().rotation * DVec3::Y;
    for step in 1..=24 {
        let angle = (step as f64) * 10f64.to_radians();
        let h_tw = [
            make_hand(l_wide, DQuat::IDENTITY, BTN_TRIGGER),
            make_hand(r_wide, DQuat::from_rotation_x(angle), BTN_TRIGGER),
        ];
        rig.update(head_pos, head_rot, &h_tw, 0, true);
        let cur_dir = rig.pose().rotation * DVec3::Y;
        assert!(prev_dir.dot(cur_dir) > 0.96);
        prev_dir = cur_dir;
    }

    let before_guard = rig.pose();
    let h_close = [
        make_hand(DVec3::new(-0.02, 1.40, -0.40), DQuat::IDENTITY, BTN_TRIGGER),
        make_hand(DVec3::new(0.02, 1.40, -0.40), DQuat::IDENTITY, BTN_TRIGGER),
    ];
    assert!(!rig.update(head_pos, head_rot, &h_close, 0, true));
    assert_eq!(rig.pose(), before_guard);

    let h_cancel = [
        make_hand(l_wide, DQuat::IDENTITY, BTN_TRIGGER | BTN_GRIP),
        make_hand(r_wide, DQuat::IDENTITY, BTN_TRIGGER),
    ];
    assert!(rig.update(head_pos, head_rot, &h_cancel, 0, true));
    assert!(!rig.is_grabbing());
    assert!((rig.pose().center_room - p0.center_room).length() < 1e-6);

    let new_head = DVec3::new(2.0, 1.50, -1.0);
    let new_rot = DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2);
    assert!(rig.update(new_head, new_rot, &idle, 1, true));
    let to_ds = (rig.pose().center_room - new_head) * DVec3::new(1.0, 0.0, 1.0);
    assert!((to_ds.length() - INITIAL_FIT_AHEAD_M).abs() < 1e-4);

    let gpu = shared_gpu();
    let mut menu = VrMenuSurface::new(gpu).unwrap();
    let left_hand = ControllerSample {
        connected: true,
        grip_pos: [-0.25, 1.25, -0.45],
        grip_rot: [0.0, 0.0, 0.0, 1.0],
        ..ControllerSample::default()
    };
    let quad = compute_menu_quad_pose(&left_hand, Vec3::new(0.0, 1.6, 0.0));
    let mut right_hand = ControllerSample {
        connected: true,
        aim_pos: [0.25, 1.35, -0.10],
        ..ControllerSample::default()
    };
    let mut button_rect = egui::Rect::NOTHING;
    let mut text_id = egui::Id::NULL;
    let mut clicked_count = 0u32;
    let mut text_buf = String::from("10");

    let first = menu
        .step_and_render(gpu, None, &right_hand, |ui| {
            let btn = ui.button("VR Action");
            button_rect = btn.rect;
            if btn.clicked() {
                clicked_count += 1;
            }
            text_id = ui.text_edit_singleline(&mut text_buf).id;
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        LosslessEncoder::decompress_bytes(&first).unwrap().len(),
        (VR_MENU_WIDTH * VR_MENU_HEIGHT * 4) as usize
    );

    let target_u = button_rect.center().x / ((VR_MENU_WIDTH as f32) / 2.0);
    let target_v = button_rect.center().y / ((VR_MENU_HEIGHT as f32) / 2.0);
    let world_target = quad.pos
        + quad.rot
            * Vec3::new(
                (target_u - 0.5) * quad.size_m[0],
                (0.5 - target_v) * quad.size_m[1],
                0.0,
            );
    let ray_origin = Vec3::from_array(right_hand.aim_pos);
    let hit = intersect_laser_with_menu(ray_origin, (world_target - ray_origin).normalize(), &quad)
        .expect("laser hits menu");
    right_hand.buttons = BTN_TRIGGER;
    let _ = menu
        .step_and_render(gpu, Some(hit), &right_hand, |ui| {
            if ui.button("VR Action").clicked() {
                clicked_count += 1;
            }
            ui.text_edit_singleline(&mut text_buf);
        })
        .unwrap();
    right_hand.buttons = 0;
    let _ = menu
        .step_and_render(gpu, Some(hit), &right_hand, |ui| {
            if ui.button("VR Action").clicked() {
                clicked_count += 1;
            }
            ui.text_edit_singleline(&mut text_buf);
        })
        .unwrap();
    assert_eq!(clicked_count, 1);

    menu.keyboard_mut()
        .open_for(text_id, KeyboardLayout::Numeric);
    menu.keyboard_mut().queue_text("5");
    menu.keyboard_mut().queue_key(egui::Key::Enter);
    menu.mark_dirty();
    let _ = menu
        .step_and_render(gpu, None, &right_hand, |ui| {
            let _ = ui.button("VR Action");
            ui.text_edit_singleline(&mut text_buf);
        })
        .unwrap();
    assert!(text_buf.contains('5'));

    menu.force_reupload();
    assert!(
        menu.step_and_render(gpu, None, &right_hand, |ui| {
            let _ = ui.button("VR Action");
            ui.text_edit_singleline(&mut text_buf);
        })
        .unwrap()
        .is_some()
    );

    let mut scroll_seen = 0.0f32;
    let mut scroll_hand = right_hand;
    scroll_hand.thumbstick = [0.85, 0.0];
    let _ = menu
        .step_and_render(gpu, Some(hit), &scroll_hand, |ui| {
            scroll_seen = ui.input(|i| i.smooth_scroll_delta.x);
            let _ = ui.button("VR Action");
            ui.text_edit_singleline(&mut text_buf);
        })
        .unwrap();
    assert!(
        scroll_seen < -1.0,
        "horizontal thumbstick on menu must emit horizontal scroll delta, got {scroll_seen}"
    );

    let mut slice = VrSliceRig::new(gpu).unwrap();
    slice.begin_place_gesture(&rig);
    assert!(slice.update_from_hand(&right_hand, true) && slice.is_placing());
    let mut confirm_hand = right_hand;
    confirm_hand.buttons = BTN_TRIGGER;
    assert!(slice.update_from_hand(&confirm_hand, true) && !slice.is_placing());
    session.close_clean();
}

#[test]
fn vr_3d_authoring_admission_gating_brush_fill_tracks_shortcuts_and_slice_offset() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let seg_ch = session
        .annotations_mut()
        .create_seg_channel("VR Seg")
        .unwrap();
    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
        seg_ch.id,
    )));
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
        SegToolKind::PaintBrush,
    )));
    session.annotations_mut().brush_3d = false;
    session.annotations_mut().brush_radius = 2.5;
    let label1 = session.annotations().active_label_id;

    let mut rig = DatasetRig::new(session.manifest());
    rig.fit_in_front_of_head(DVec3::new(0.0, 1.5, 0.0), DQuat::IDENTITY);
    let pseq = rig.placement_seq();
    assert!(!is_shown_frame_synchronized(None, 0, 0, pseq));
    assert!(!is_shown_frame_synchronized(Some(1), pseq, 0, pseq));
    assert!(is_shown_frame_synchronized(Some(0), pseq, 0, pseq));

    let gpu = shared_gpu();
    let mut authoring = VrAuthoringState::default();
    let mut router = VrInputRouter::default();
    let mut slice = VrSliceRig::new(gpu).unwrap();
    let left_idle = hand_with_tip_at(DVec3::new(-0.3, 1.3, -0.5), 0, [0.0, 0.0]);
    let center_room = dataset_to_room(&rig, DVec3::new(32.5, 32.5, 32.5));

    let stale = authoring.step(
        &mut session,
        &VrAuthoringStepInput {
            rig: &rig,
            hands: &[
                left_idle,
                hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0]),
            ],
            allow_authoring: true,
            shown_timepoint: Some(1),
            shown_placement_seq: pseq,
            volume_lod: 0,
            rig_cancel_latched: rig.is_cancel_latched(),
            head_fwd_ds: DVec3::NEG_Z,
            vr_slice: None,
        },
    );
    assert!(stale.hover.is_some() && !stale.is_active_stroke);

    let step_auth = |authoring: &mut VrAuthoringState,
                     session: &mut ViewerSession,
                     left: ControllerSample,
                     right: ControllerSample| {
        authoring.step(
            session,
            &VrAuthoringStepInput {
                rig: &rig,
                hands: &[left, right],
                allow_authoring: true,
                shown_timepoint: Some(0),
                shown_placement_seq: pseq,
                volume_lod: 0,
                rig_cancel_latched: rig.is_cancel_latched(),
                head_fwd_ds: DVec3::NEG_Z,
                vr_slice: None,
            },
        )
    };

    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, 0, [0.0, 0.0]),
    );
    assert!(
        step_auth(
            &mut authoring,
            &mut session,
            left_idle,
            hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0])
        )
        .is_active_stroke
    );
    let left_cancel = hand_with_tip_at(DVec3::new(-0.3, 1.3, -0.5), BTN_GRIP, [0.0, 0.0]);
    assert!(
        !step_auth(
            &mut authoring,
            &mut session,
            left_cancel,
            hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0])
        )
        .is_active_stroke
    );
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 32])
            .unwrap(),
        0
    );

    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, 0, [0.0, 0.0]),
    );
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0]),
    );
    let moved_room = dataset_to_room(&rig, DVec3::new(34.5, 32.5, 32.5));
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(moved_room, BTN_TRIGGER, [0.0, 0.0]),
    );
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(moved_room, 0, [0.0, 0.0]),
    );
    assert!(!session.annotations().brush_3d);
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 34])
            .unwrap(),
        label1
    );

    let t0 = Instant::now();
    assert!(router.step(&mut InputStepArgs {
        session: &mut session,
        slice: &mut slice,
        right_hand: &hand_with_tip_at(moved_room, BTN_PRIMARY, [0.0, 0.0]),
        allow_shortcuts: true,
        now: t0,
    }));
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 32])
            .unwrap(),
        0
    );
    assert!(router.step(&mut InputStepArgs {
        session: &mut session,
        slice: &mut slice,
        right_hand: &hand_with_tip_at(moved_room, BTN_SECONDARY, [0.0, 0.0]),
        allow_shortcuts: true,
        now: t0 + Duration::from_millis(50),
    }));
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 32])
            .unwrap(),
        label1
    );
    let _ = session.annotations_mut().undo_seg();

    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
        SegToolKind::PaintFill,
    )));
    session.annotations_mut().fill_tolerance_pct = 20.0;
    assert!(
        step_auth(
            &mut authoring,
            &mut session,
            left_idle,
            hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0])
        )
        .mutated
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.annotations().is_seg_job_running() && Instant::now() < deadline {
        let _ = session.annotations_mut().poll_pending_seg_job();
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = session.annotations_mut().poll_pending_seg_job();
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [20, 20, 20])
            .unwrap(),
        label1
    );

    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, 0, [0.0, 0.0]),
    );
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
        SegToolKind::EraseFill,
    )));
    assert!(
        step_auth(
            &mut authoring,
            &mut session,
            left_idle,
            hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0])
        )
        .mutated
    );
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 32])
            .unwrap(),
        0
    );

    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, 0, [0.0, 0.0]),
    );
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
        SegToolKind::PaintBrush,
    )));
    session.annotations_mut().brush_radius = 1.0;
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0]),
    );
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, 0, [0.0, 0.0]),
    );
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 32])
            .unwrap(),
        label1
    );
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 34])
            .unwrap(),
        0
    );
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
        SegToolKind::ExpandShrink,
    )));
    session.annotations_mut().expand_shrink_voxels = 2;
    let morph_hover = step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, 0, [0.0, 0.0]),
    );
    assert!(
        morph_hover.hover.is_some(),
        "ExpandShrink tool must show a 3D hover sphere in VR"
    );
    assert!(
        step_auth(
            &mut authoring,
            &mut session,
            left_idle,
            hand_with_tip_at(center_room, BTN_TRIGGER, [0.0, 0.0])
        )
        .mutated
    );
    let morph_deadline = Instant::now() + Duration::from_secs(5);
    while session.annotations().is_seg_job_running() && Instant::now() < morph_deadline {
        let _ = session.annotations_mut().poll_pending_seg_job();
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = session.annotations_mut().poll_pending_seg_job();
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 34])
            .unwrap(),
        label1
    );
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(center_room, 0, [0.0, 0.0]),
    );

    let track_ch = session
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_channel("VR Tracks")
        .unwrap();
    session.annotations_mut().active_track_channel = Some(track_ch.id);
    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(
        track_ch.id,
    )));
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
        TrackToolKind::Place,
    )));
    let p1_room = dataset_to_room(&rig, DVec3::new(24.0, 26.0, 28.0));
    let p2_ds = DVec3::new(38.0, 34.0, 22.0);
    let p2_room = dataset_to_room(&rig, p2_ds);
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(p1_room, 0, [0.0, 0.0]),
    );
    assert!(
        step_auth(
            &mut authoring,
            &mut session,
            left_idle,
            hand_with_tip_at(p1_room, BTN_TRIGGER, [0.0, 0.0])
        )
        .mutated
    );
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(p1_room, 0, [0.0, 0.0]),
    );
    assert!(
        session.annotations().hovered_track_id.is_some(),
        "hovering near a track point in VR must populate hovered_track_id"
    );
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
        TrackToolKind::Edit,
    )));
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(p1_room, BTN_TRIGGER, [0.0, 0.0]),
    );
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(p2_room, BTN_TRIGGER, [0.0, 0.0]),
    );
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(p2_room, 0, [0.0, 0.0]),
    );
    let pts = session
        .annotations()
        .tracks()
        .unwrap()
        .points_for_channel(track_ch.id)
        .unwrap();
    assert!(DVec3::new(pts[0].x, pts[0].y, pts[0].z).distance(p2_ds) < 1e-3);

    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
        TrackToolKind::Erase,
    )));
    step_auth(
        &mut authoring,
        &mut session,
        left_idle,
        hand_with_tip_at(p2_room, BTN_TRIGGER, [0.0, 0.0]),
    );
    assert!(
        session
            .annotations()
            .tracks()
            .unwrap()
            .points_for_channel(track_ch.id)
            .unwrap()
            .is_empty()
    );

    assert!(router.step(&mut InputStepArgs {
        session: &mut session,
        slice: &mut slice,
        right_hand: &hand_with_tip_at(p2_room, 0, [0.9, 0.0]),
        allow_shortcuts: true,
        now: t0 + Duration::from_millis(120),
    }));
    assert_eq!(session.state().timepoint, 1);

    slice.set_mode(VrSliceMode::ClipOnly, &rig);
    let plane_clip_only = slice.clip_plane_world(&rig).unwrap();
    slice.set_mode(VrSliceMode::ClipAndSlice, &rig);
    let plane_clip_slice = slice.clip_plane_world(&rig).unwrap();
    let expected_delta = -(VR_SLICE_ANTI_FLICKER_M * rig.um_per_meter());
    assert!(((plane_clip_slice[3] - plane_clip_only[3]) - expected_delta).abs() < 1e-6);

    let slice_origin = slice.to_slice_plane(&rig).origin_world;
    let eval_clip = |cp: [f64; 4], p: DVec3| cp[0] * p.x + cp[1] * p.y + cp[2] * p.z + cp[3];
    let near_pt = slice_origin + DVec3::Z * 4.0;
    let far_pt = slice_origin - DVec3::Z * (VR_SLICE_ANTI_FLICKER_M * rig.um_per_meter() + 4.0);
    assert!(
        eval_clip(plane_clip_only, near_pt) < 0.0,
        "near half toward user must be clipped"
    );
    assert!(
        eval_clip(plane_clip_only, far_pt) > 0.0,
        "far half behind slice must be kept"
    );
    assert!(
        eval_clip(plane_clip_slice, slice_origin) < 0.0,
        "ClipAndSlice offset must place cut boundary behind slice quad"
    );

    let before_nudge = slice.to_slice_plane(&rig).origin_world;
    assert!(router.step(&mut InputStepArgs {
        session: &mut session,
        slice: &mut slice,
        right_hand: &hand_with_tip_at(p2_room, 0, [0.0, -0.8]),
        allow_shortcuts: true,
        now: t0 + Duration::from_millis(200),
    }));
    let after_nudge = slice.to_slice_plane(&rig).origin_world;
    assert!(
        after_nudge.z < before_nudge.z - 1e-4,
        "pushing stick forward must move slice deeper (-Z): before={before_nudge:?} after={after_nudge:?}"
    );

    slice.set_mode(VrSliceMode::Off, &rig);
    let lbl2 = session
        .annotations_mut()
        .allocate_label(Some("Label 2"))
        .unwrap()
        .label_id;
    session.annotations_mut().active_label_id = label1;
    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
        seg_ch.id,
    )));
    assert!(router.step(&mut InputStepArgs {
        session: &mut session,
        slice: &mut slice,
        right_hand: &hand_with_tip_at(p2_room, 0, [0.0, -0.9]),
        allow_shortcuts: true,
        now: t0 + Duration::from_millis(500),
    }));
    assert_eq!(session.annotations().active_label_id, lbl2);

    let mut lighting = session.state().volume_params.lighting;
    lighting.tied_to_camera = false;
    lighting.direction_view = [-0.6, 0.8, 0.0];
    session.dispatch(ViewerCommand::SetLighting(lighting));
    let pose = VrPoseSnapshot {
        generation: 1,
        pose_seq: 1,
        timestamp_us: 0,
        mode_ar: false,
        head_pos: [0.0, 1.5, 0.0],
        head_rot: [0.0, 0.0, 0.0, 1.0],
        eyes: [EyePoseFrustum::default(); 2],
        hands: [left_idle, hand_with_tip_at(p2_room, 0, [0.0, 0.0])],
        reference_reset_seq: 0,
    };
    let quad = compute_menu_quad_pose(&left_idle, Vec3::new(0.0, 1.5, 0.0));
    let overlay = build_scene_overlay(&SceneOverlayInput {
        generation: 1,
        rig: &rig,
        pose: &pose,
        menu_quad: Some(&quad),
        laser_allowed: true,
        laser_hit: None,
        laser_origin: glam::Vec3::ZERO,
        laser_dir: glam::Vec3::NEG_Z,
        session: &session,
    });
    assert!(overlay.label_indicator.visible && overlay.ceiling_light.visible);
    assert!(overlay.laser_active);
    let expected_light =
        rig.pose().center_room + m4d_vr::detached_room_light_dir(lighting.direction_view) * 0.95;
    let actual_light = DVec3::new(
        f64::from(overlay.ceiling_light.pos[0]),
        f64::from(overlay.ceiling_light.pos[1]),
        f64::from(overlay.ceiling_light.pos[2]),
    );
    assert!(
        actual_light.distance(expected_light) < 1e-4,
        "ceiling light indicator must track lighting.direction_view"
    );

    let suppressed_overlay = build_scene_overlay(&SceneOverlayInput {
        generation: 1,
        rig: &rig,
        pose: &pose,
        menu_quad: Some(&quad),
        laser_allowed: false,
        laser_hit: None,
        laser_origin: glam::Vec3::ZERO,
        laser_dir: glam::Vec3::NEG_Z,
        session: &session,
    });
    assert!(
        !suppressed_overlay.laser_active && !suppressed_overlay.laser_hit_valid,
        "laser must stay suppressed when laser_allowed is false"
    );
    session.close_clean();
}
