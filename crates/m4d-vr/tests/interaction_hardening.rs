use glam::{DQuat, DVec3, Vec3};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_video_enc::VideoCodec;
use m4d_viewer::{
    ActiveTool, ChannelSelection, MemoryBudgets, SegToolKind, TrackToolKind, ViewerCommand,
    ViewerSession,
};
use m4d_vr::lan::tls::load_or_create_tls_config_in;
use m4d_vr::{
    BTN_GRIP, BTN_TRIGGER, ControllerSample, DatasetRig, EyePoseFrustum, GRIP_CONTACT_OFFSET_M,
    KeyboardLayout, StereoFrameRequest, StereoPipeline, VR_MENU_HEIGHT, VR_MENU_WIDTH,
    VrAuthoringState, VrAuthoringStepInput, VrCompression, VrMenuSurface, VrPreferences,
    VrSliceMode, VrSliceRig, compute_menu_quad_pose, intersect_laser_with_menu,
};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tempfile::tempdir;

static SHARED_GPU: OnceLock<GpuContext> = OnceLock::new();

fn shared_gpu() -> &'static GpuContext {
    SHARED_GPU.get_or_init(|| GpuContext::new_headless().expect("headless GPU"))
}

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

fn hand_with_tip_at(tip_room: DVec3, buttons: u16) -> ControllerSample {
    let grip_pos = tip_room - GRIP_CONTACT_OFFSET_M;
    make_hand(grip_pos, DQuat::IDENTITY, buttons)
}

fn laser_for_point(
    quad: &m4d_vr::MenuQuadPose,
    aim_origin: Vec3,
    pt: egui::Pos2,
) -> m4d_vr::LaserHit {
    let u = pt.x / ((VR_MENU_WIDTH as f32) / 2.0);
    let v = pt.y / ((VR_MENU_HEIGHT as f32) / 2.0);
    let world_target = quad.pos
        + quad.rot * Vec3::new((u - 0.5) * quad.size_m[0], (0.5 - v) * quad.size_m[1], 0.0);
    intersect_laser_with_menu(aim_origin, (world_target - aim_origin).normalize(), quad)
        .expect("laser hits target point")
}

#[test]
fn vr_rig_grab_menu_sweep_cancel_latch_nan_guard_and_slice_mode_reset() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut rig = DatasetRig::new(session.manifest());
    let head_pos = DVec3::new(0.0, 1.65, 0.0);
    let head_rot = DQuat::IDENTITY;
    let idle = [ControllerSample::default(); 2];
    assert!(rig.update(head_pos, head_rot, &idle, 0, true));

    let h_start = [
        make_hand(DVec3::new(-0.15, 1.30, -0.45), DQuat::IDENTITY, BTN_TRIGGER),
        make_hand(DVec3::new(0.15, 1.30, -0.45), DQuat::IDENTITY, BTN_TRIGGER),
    ];
    rig.update(head_pos, head_rot, &h_start, 0, true);
    assert!(rig.is_grabbing());

    let h_sweep = [
        make_hand(DVec3::new(-0.22, 1.35, -0.42), DQuat::IDENTITY, BTN_TRIGGER),
        make_hand(DVec3::new(0.22, 1.35, -0.42), DQuat::IDENTITY, BTN_TRIGGER),
    ];
    assert!(rig.update(head_pos, head_rot, &h_sweep, 0, false));
    assert!(rig.is_grabbing());

    let h_cancel = [
        make_hand(
            DVec3::new(-0.22, 1.35, -0.42),
            DQuat::IDENTITY,
            BTN_TRIGGER | BTN_GRIP,
        ),
        make_hand(DVec3::new(0.22, 1.35, -0.42), DQuat::IDENTITY, BTN_TRIGGER),
    ];
    assert!(rig.update(head_pos, head_rot, &h_cancel, 0, true));
    assert!(!rig.is_grabbing());

    assert!(!rig.update(head_pos, head_rot, &h_sweep, 0, false));
    assert!(!rig.is_grabbing());
    assert!(!rig.update(head_pos, head_rot, &h_sweep, 0, true));
    assert!(!rig.is_grabbing());

    rig.update(head_pos, head_rot, &idle, 0, true);
    let valid_pose = rig.pose();
    assert!(!rig.update(DVec3::new(f64::NAN, 1.5, 0.0), head_rot, &idle, 99, true));
    assert_eq!(rig.pose(), valid_pose);
    let nan_hands = [
        make_hand(
            DVec3::new(f64::NAN, 1.3, -0.4),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
        make_hand(DVec3::new(0.15, 1.3, -0.4), DQuat::IDENTITY, BTN_TRIGGER),
    ];
    assert!(!rig.update(head_pos, head_rot, &nan_hands, 0, true));
    assert!(rig.pose().center_room.is_finite());
    assert!(rig.pose().rotation.is_finite());
    assert!(rig.pose().meters_per_um.is_finite());

    let nan_eye = EyePoseFrustum {
        pos: [f32::NAN, 1.5, 0.0],
        rot: [f32::NAN, 0.0, 0.0, 1.0],
        tan_left: f32::NAN,
        tan_right: 1.0,
        tan_bottom: -1.0,
        tan_top: 1.0,
    };
    let cam = rig.eye_to_camera_view(&nan_eye, [512, 512], f64::NAN);
    assert!(cam.eye_world.is_finite() && cam.orientation.is_finite());

    let gpu = shared_gpu();
    let mut slice = VrSliceRig::new(gpu).unwrap();
    slice.begin_place_gesture(&rig);
    assert_eq!(slice.mode(), VrSliceMode::ClipAndSlice);
    assert!(slice.is_placing());
    let expected_half_m =
        ((rig.extent_um() * rig.pose().meters_per_um).max_element() * 0.55).clamp(0.12, 0.55);
    let actual_half_m = slice.to_slice_plane(&rig).half_extent_uv[0] / rig.um_per_meter();
    assert!((actual_half_m - expected_half_m).abs() < 1e-4);

    slice.set_mode(VrSliceMode::Off, &rig);
    assert!(!slice.is_placing());
    session.close_clean();
}

#[test]
fn vr_authoring_recenter_timepoint_menu_throttle_and_keyboard_hardening() {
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
    session.annotations_mut().brush_radius = 2.0;

    let mut rig = DatasetRig::new(session.manifest());
    rig.fit_in_front_of_head(DVec3::new(0.0, 1.5, 0.0), DQuat::IDENTITY);
    let pseq = rig.placement_seq();
    let left_idle = hand_with_tip_at(DVec3::new(-0.3, 1.3, -0.5), 0);
    let center_room = rig.dataset_to_room(DVec3::new(32.5, 32.5, 32.5));

    let mut authoring = VrAuthoringState::default();
    let started = authoring.step(
        &mut session,
        &VrAuthoringStepInput {
            rig: &rig,
            hands: &[left_idle, hand_with_tip_at(center_room, BTN_TRIGGER)],
            allow_authoring: true,
            shown_timepoint: Some(0),
            shown_placement_seq: pseq,
            volume_lod: 0,
            rig_cancel_latched: rig.is_cancel_latched(),
            head_fwd_ds: DVec3::NEG_Z,
            vr_slice: None,
        },
    );
    assert!(started.is_active_stroke);

    rig.fit_in_front_of_head(DVec3::new(1.0, 1.5, 0.0), DQuat::IDENTITY);
    let after_recenter = authoring.step(
        &mut session,
        &VrAuthoringStepInput {
            rig: &rig,
            hands: &[left_idle, hand_with_tip_at(center_room, BTN_TRIGGER)],
            allow_authoring: true,
            shown_timepoint: Some(0),
            shown_placement_seq: rig.placement_seq(),
            volume_lod: 0,
            rig_cancel_latched: rig.is_cancel_latched(),
            head_fwd_ds: DVec3::NEG_Z,
            vr_slice: None,
        },
    );
    assert!(!after_recenter.is_active_stroke);
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 32])
            .unwrap(),
        0
    );

    authoring.step(
        &mut session,
        &VrAuthoringStepInput {
            rig: &rig,
            hands: &[left_idle, hand_with_tip_at(center_room, 0)],
            allow_authoring: true,
            shown_timepoint: Some(0),
            shown_placement_seq: rig.placement_seq(),
            volume_lod: 0,
            rig_cancel_latched: rig.is_cancel_latched(),
            head_fwd_ds: DVec3::NEG_Z,
            vr_slice: None,
        },
    );
    let tr_ch = session
        .annotations_mut()
        .create_track_channel("VR Tracks")
        .unwrap();
    let tid = session
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(tr_ch.id, Some("T1"), None)
        .unwrap()
        .id;
    let orig_pt = DVec3::new(32.0, 32.0, 32.0);
    session
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .set_point(tid, 0, [orig_pt.x, orig_pt.y, orig_pt.z])
        .unwrap();
    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(
        tr_ch.id,
    )));
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
        TrackToolKind::Edit,
    )));
    let pt_room = rig.dataset_to_room(orig_pt);
    assert!(
        authoring
            .step(
                &mut session,
                &VrAuthoringStepInput {
                    rig: &rig,
                    hands: &[left_idle, hand_with_tip_at(pt_room, BTN_TRIGGER)],
                    allow_authoring: true,
                    shown_timepoint: Some(0),
                    shown_placement_seq: rig.placement_seq(),
                    volume_lod: 0,
                    rig_cancel_latched: rig.is_cancel_latched(),
                    head_fwd_ds: DVec3::NEG_Z,
                    vr_slice: None,
                },
            )
            .is_active_stroke
    );
    session.dispatch(ViewerCommand::SetTimepoint(1));
    assert!(
        !authoring
            .step(
                &mut session,
                &VrAuthoringStepInput {
                    rig: &rig,
                    hands: &[left_idle, hand_with_tip_at(pt_room, BTN_TRIGGER)],
                    allow_authoring: true,
                    shown_timepoint: Some(1),
                    shown_placement_seq: rig.placement_seq(),
                    volume_lod: 0,
                    rig_cancel_latched: rig.is_cancel_latched(),
                    head_fwd_ds: DVec3::NEG_Z,
                    vr_slice: None,
                },
            )
            .is_active_stroke
    );
    assert!(session.annotations().drag_track_override.is_none());

    let gpu = shared_gpu();
    let mut menu = VrMenuSurface::new(gpu).unwrap();
    let left_hand = ControllerSample {
        connected: true,
        grip_pos: [-0.25, 1.25, -0.45],
        grip_rot: [0.0, 0.0, 0.0, 1.0],
        ..ControllerSample::default()
    };
    let quad = compute_menu_quad_pose(&left_hand, Vec3::new(0.0, 1.6, 0.0));
    let aim_origin = Vec3::new(0.25, 1.35, -0.10);
    let right_hand = ControllerSample {
        connected: true,
        aim_pos: aim_origin.to_array(),
        ..ControllerSample::default()
    };

    let mut btn_rect = egui::Rect::NOTHING;
    let mut field_a_rect = egui::Rect::NOTHING;
    let mut field_b_rect = egui::Rect::NOTHING;
    let mut field_a_id = egui::Id::NULL;
    let mut field_b_id = egui::Id::NULL;
    let mut empty_rect = egui::Rect::NOTHING;
    let mut buf_a = String::from("12");
    let mut buf_b = String::from("34");
    let mut clicks = 0u32;

    let _ = menu
        .step_and_render(gpu, None, &right_hand, |ui| {
            let b = ui.button("QuickClick");
            btn_rect = b.rect;
            if b.clicked() {
                clicks += 1;
            }
            let ra = ui.text_edit_singleline(&mut buf_a);
            field_a_rect = ra.rect;
            field_a_id = ra.id;
            let rb = ui.text_edit_singleline(&mut buf_b);
            field_b_rect = rb.rect;
            field_b_id = rb.id;
            let (_, sp) = ui.allocate_space(egui::vec2(200.0, 40.0));
            empty_rect = sp;
        })
        .unwrap();

    let btn_hit = laser_for_point(&quad, aim_origin, btn_rect.center());
    let step_menu = |menu: &mut VrMenuSurface,
                     hit: Option<m4d_vr::LaserHit>,
                     buttons: u16,
                     buf_a: &mut String,
                     buf_b: &mut String,
                     clicks: &mut u32| {
        let mut rh = right_hand;
        rh.buttons = buttons;
        menu.step_input_only(gpu, hit, &rh, |ui| {
            if ui.button("QuickClick").clicked() {
                *clicks += 1;
            }
            ui.text_edit_singleline(buf_a);
            ui.text_edit_singleline(buf_b);
            ui.allocate_space(egui::vec2(200.0, 40.0));
        });
    };

    step_menu(
        &mut menu,
        Some(btn_hit),
        BTN_TRIGGER,
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    step_menu(
        &mut menu,
        Some(btn_hit),
        0,
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    assert_eq!(clicks, 1);

    step_menu(
        &mut menu,
        Some(btn_hit),
        BTN_TRIGGER,
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    menu.set_visible(false);
    menu.set_visible(true);
    for _ in 0..3 {
        step_menu(
            &mut menu,
            Some(btn_hit),
            BTN_TRIGGER,
            &mut buf_a,
            &mut buf_b,
            &mut clicks,
        );
    }
    step_menu(
        &mut menu,
        Some(btn_hit),
        0,
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    assert_eq!(
        clicks, 1,
        "holding trigger across hide/show must not synthesize a phantom click"
    );
    step_menu(
        &mut menu,
        Some(btn_hit),
        BTN_TRIGGER,
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    step_menu(
        &mut menu,
        Some(btn_hit),
        0,
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    assert_eq!(clicks, 2);

    let click_pt = |menu: &mut VrMenuSurface,
                    pt: egui::Pos2,
                    buf_a: &mut String,
                    buf_b: &mut String,
                    clicks: &mut u32| {
        let hit = laser_for_point(&quad, aim_origin, pt);
        step_menu(menu, Some(hit), BTN_TRIGGER, buf_a, buf_b, clicks);
        step_menu(menu, Some(hit), 0, buf_a, buf_b, clicks);
    };

    click_pt(
        &mut menu,
        field_a_rect.center(),
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    assert!(menu.keyboard().is_visible());
    assert_eq!(menu.keyboard().target_id(), Some(field_a_id));

    let mut key5_center = None;
    let ctx_probe = menu.context().clone();
    let mut probe_out = ctx_probe.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2((VR_MENU_WIDTH as f32) / 2.0, (VR_MENU_HEIGHT as f32) / 2.0),
            )),
            ..Default::default()
        },
        |ui| {
            egui::Panel::bottom("vr-virtual-keyboard")
                .default_size(232.0)
                .show_separator_line(false)
                .show(ui, |ui| {
                    menu.keyboard_mut().show(ui);
                });
            ui.scope_builder(
                egui::UiBuilder::new().scope_id(egui::Id::unique("vr-menu-body")),
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let _ = ui.button("QuickClick");
                        ui.text_edit_singleline(&mut buf_a);
                        ui.text_edit_singleline(&mut buf_b);
                        ui.allocate_space(egui::vec2(200.0, 40.0));
                    });
                },
            );
        },
    );
    probe_out.textures_delta.clear();
    for cs in &probe_out.shapes {
        if let egui::epaint::Shape::Text(t) = &cs.shape
            && t.galley.text() == "5"
        {
            key5_center = Some(t.galley.rect.translate(t.pos.to_vec2()).center());
        }
    }
    let key5_pt = key5_center.expect("key 5 on virtual keyboard");
    click_pt(&mut menu, key5_pt, &mut buf_a, &mut buf_b, &mut clicks);
    step_menu(&mut menu, None, 0, &mut buf_a, &mut buf_b, &mut clicks);
    assert!(
        menu.keyboard().is_visible(),
        "clicking a virtual keyboard key must keep keyboard open across pointer-down and pointer-up"
    );
    assert!(
        buf_a.contains('5'),
        "real TextEdit must receive clicked virtual keyboard key, got {buf_a:?}"
    );

    click_pt(
        &mut menu,
        field_b_rect.center(),
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    assert!(menu.keyboard().is_visible());
    assert_eq!(menu.keyboard().target_id(), Some(field_b_id));

    click_pt(
        &mut menu,
        empty_rect.center(),
        &mut buf_a,
        &mut buf_b,
        &mut clicks,
    );
    assert!(!menu.keyboard().is_visible());

    menu.keyboard_mut()
        .open_for(field_a_id, KeyboardLayout::Numeric);
    menu.keyboard_mut().queue_text("9");
    menu.keyboard_mut().close();
    let kb_ctx_ref = menu.context().clone();
    assert!(
        menu.keyboard_mut().take_events(&kb_ctx_ref).is_empty(),
        "VirtualKeyboard::close must purge queued_events"
    );

    let mut kb = m4d_vr::VirtualKeyboard::default();
    let kb_ctx = egui::Context::default();
    kb.open_for(field_a_id, KeyboardLayout::Numeric);
    let mut run_kb = |events: Vec<egui::Event>| {
        let mut out = kb_ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(512.0, 640.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                kb.show(ui);
            },
        );
        out.textures_delta.clear();
        out.shapes
    };
    let _ = run_kb(Vec::new());
    let shapes = run_kb(Vec::new());
    let cc = shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "Clear" => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .expect("Clear button");
    let _ = run_kb(vec![
        egui::Event::PointerMoved(cc),
        egui::Event::PointerButton {
            pos: cc,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    let _ = run_kb(vec![egui::Event::PointerButton {
        pos: cc,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    let evs = kb.take_events(&kb_ctx);
    let saw_a_press = evs.iter().any(|e| {
        matches!(
            e,
            egui::Event::Key {
                key: egui::Key::A,
                pressed: true,
                modifiers,
                ..
            } if modifiers.command
        )
    });
    let saw_a_release = evs.iter().any(|e| {
        matches!(
            e,
            egui::Event::Key {
                key: egui::Key::A,
                pressed: false,
                modifiers,
                ..
            } if modifiers.command
        )
    });
    assert!(saw_a_press && saw_a_release);
    session.close_clean();
}

#[test]
fn vr_virtual_keyboard_preserves_drag_value_edit_across_taps_and_cancel() {
    let gpu = shared_gpu();
    let mut menu = VrMenuSurface::new(gpu).unwrap();
    let left_hand = ControllerSample {
        connected: true,
        grip_pos: [-0.25, 1.25, -0.45],
        grip_rot: [0.0, 0.0, 0.0, 1.0],
        ..ControllerSample::default()
    };
    let quad = compute_menu_quad_pose(&left_hand, Vec3::new(0.0, 1.6, 0.0));
    let aim_origin = Vec3::new(0.25, 1.35, -0.10);
    let right_hand = ControllerSample {
        connected: true,
        aim_pos: aim_origin.to_array(),
        ..ControllerSample::default()
    };
    let mut val = 100.0_f64;
    let mut commits: Vec<f64> = Vec::new();
    let mut dv_rect = egui::Rect::NOTHING;

    let step = |menu: &mut VrMenuSurface,
                hit: Option<m4d_vr::LaserHit>,
                buttons: u16,
                val: &mut f64,
                commits: &mut Vec<f64>,
                dv_rect: &mut egui::Rect| {
        let mut sample = right_hand;
        sample.buttons = buttons;
        menu.step_input_only(gpu, hit, &sample, |ui| {
            let resp = ui.add(
                egui::DragValue::new(val)
                    .update_while_editing(false)
                    .min_decimals(0)
                    .max_decimals(0),
            );
            *dv_rect = resp.rect;
            if resp.changed() {
                commits.push(*val);
            }
        });
    };

    let click = |menu: &mut VrMenuSurface,
                 pt: egui::Pos2,
                 val: &mut f64,
                 commits: &mut Vec<f64>,
                 dv_rect: &mut egui::Rect| {
        let hit = laser_for_point(&quad, aim_origin, pt);
        step(menu, Some(hit), BTN_TRIGGER, val, commits, dv_rect);
        step(menu, Some(hit), 0, val, commits, dv_rect);
        step(menu, None, 0, val, commits, dv_rect);
    };

    let probe_keys = |menu: &mut VrMenuSurface, val: &mut f64| {
        let mut rects: std::collections::HashMap<String, egui::Pos2> =
            std::collections::HashMap::new();
        let out = menu.context().clone().run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2((VR_MENU_WIDTH as f32) / 2.0, (VR_MENU_HEIGHT as f32) / 2.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::Panel::bottom("vr-virtual-keyboard")
                    .default_size(232.0)
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        menu.keyboard_mut().show(ui);
                    });
                ui.scope_builder(
                    egui::UiBuilder::new().scope_id(egui::Id::unique("vr-menu-body")),
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            ui.add(
                                egui::DragValue::new(val)
                                    .update_while_editing(false)
                                    .min_decimals(0)
                                    .max_decimals(0),
                            );
                        });
                    },
                );
            },
        );
        for cs in &out.shapes {
            if let egui::epaint::Shape::Text(t) = &cs.shape {
                rects.insert(
                    t.galley.text().to_string(),
                    t.galley.rect.translate(t.pos.to_vec2()).center(),
                );
            }
        }
        rects
    };

    let _ = menu
        .step_and_render(gpu, None, &right_hand, |ui| {
            let resp = ui.add(
                egui::DragValue::new(&mut val)
                    .update_while_editing(false)
                    .min_decimals(0)
                    .max_decimals(0),
            );
            dv_rect = resp.rect;
        })
        .unwrap();
    click(
        &mut menu,
        dv_rect.center(),
        &mut val,
        &mut commits,
        &mut dv_rect,
    );
    assert!(menu.keyboard().is_visible());

    let keys0 = probe_keys(&mut menu, &mut val);
    let k123 = *keys0.get("123").expect("123 mode key");
    click(&mut menu, k123, &mut val, &mut commits, &mut dv_rect);
    assert!(menu.keyboard().is_visible());

    let keys_num = probe_keys(&mut menu, &mut val);
    let k4 = *keys_num.get("4").expect("key 4");
    let k5 = *keys_num.get("5").expect("key 5");
    let k9 = *keys_num.get("9").expect("key 9");
    let k_apply = *keys_num.get("Apply").expect("Apply key");
    let k_cancel = *keys_num.get("Cancel").expect("Cancel key");

    click(&mut menu, k4, &mut val, &mut commits, &mut dv_rect);
    assert!(
        commits.is_empty(),
        "tapping first digit must not prematurely commit DragValue: {commits:?}"
    );
    click(&mut menu, k5, &mut val, &mut commits, &mut dv_rect);
    assert!(
        commits.is_empty(),
        "tapping second digit must not prematurely commit DragValue: {commits:?}"
    );
    click(&mut menu, k_apply, &mut val, &mut commits, &mut dv_rect);
    assert_eq!(val, 45.0, "Apply must commit full multi-digit 45");
    assert_eq!(commits, vec![45.0]);

    commits.clear();
    click(
        &mut menu,
        dv_rect.center(),
        &mut val,
        &mut commits,
        &mut dv_rect,
    );
    assert!(menu.keyboard().is_visible());
    click(&mut menu, k9, &mut val, &mut commits, &mut dv_rect);
    click(&mut menu, k_cancel, &mut val, &mut commits, &mut dv_rect);
    assert_eq!(val, 45.0, "Cancel must discard draft without committing");
    assert!(commits.is_empty());
}

#[test]
fn vr_tls_cert_expiry_regeneration_and_stereo_hw_fallback_latch() {
    let dir = tempdir().unwrap();
    let tls_dir = dir.path().join("tls");
    let ips = [IpAddr::V4(Ipv4Addr::LOCALHOST)];

    load_or_create_tls_config_in(Some(&tls_dir), &ips, 20_000).unwrap();
    let cert1 = std::fs::read(tls_dir.join("cert.der")).unwrap();
    load_or_create_tls_config_in(Some(&tls_dir), &ips, 20_010).unwrap();
    assert_eq!(cert1, std::fs::read(tls_dir.join("cert.der")).unwrap());

    load_or_create_tls_config_in(Some(&tls_dir), &ips, 19_990).unwrap();
    let cert_back_clock = std::fs::read(tls_dir.join("cert.der")).unwrap();
    assert_ne!(cert1, cert_back_clock);

    load_or_create_tls_config_in(Some(&tls_dir), &ips, 20_350).unwrap();
    let cert_renewed = std::fs::read(tls_dir.join("cert.der")).unwrap();
    assert_ne!(cert_back_clock, cert_renewed);

    std::fs::remove_file(tls_dir.join("expires_day.txt")).unwrap();
    load_or_create_tls_config_in(Some(&tls_dir), &ips, 20_351).unwrap();
    assert_ne!(
        cert_renewed,
        std::fs::read(tls_dir.join("cert.der")).unwrap()
    );

    let gpu = shared_gpu();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, 128 * 1024 * 1024).unwrap();
    let prefs = VrPreferences {
        compression: VrCompression::AutoHardware,
        eye_size: 512,
        interactive_scale: true,
        ..VrPreferences::default()
    };
    let mut pipe = StereoPipeline::new(gpu, prefs).unwrap();
    let failed_initially = pipe.active_backend() == m4d_video_enc::EncoderBackendKind::LosslessZstd;
    if failed_initially {
        assert!(pipe.is_hw_codec_failed(VideoCodec::H264));
    }

    let rig = DatasetRig::new(session.manifest());
    let eye = EyePoseFrustum::default();
    let t0 = Instant::now();
    for (motion, dt_ms) in [(true, 0u64), (false, 200u64), (true, 250u64)] {
        let now = t0 + Duration::from_millis(dt_ms);
        let sz = pipe.desired_eye_size(motion, now);
        let v = rig.eye_to_camera_view(&eye, sz, 1.0);
        let out = pipe
            .render_and_encode(
                gpu,
                &renderer,
                &StereoFrameRequest {
                    manifest: session.manifest(),
                    eye_views: [&v, &v],
                    eye_foveation: [m4d_render::FoveationParams::default(); 2],
                    lod: 0,
                    channel_count: 1,
                    params: &session.state().volume_params,
                    extra_lines: &[],
                    eye_opaque_triangles: [&[], &[]],
                    track_spheres: &[],
                    slice_planes_3d: &[],
                    hover: None,
                    passthrough: false,
                    force_idr: true,
                    motion_active: motion,
                    now,
                },
            )
            .unwrap();
        assert_eq!([out.eye_width, out.eye_height], sz);
        if failed_initially {
            assert!(pipe.is_hw_codec_failed(VideoCodec::H264));
        }
    }
    if failed_initially {
        let mut updated = prefs;
        updated.bitrate_mbps = 50;
        pipe.set_preferences(updated);
        assert!(!pipe.is_hw_codec_failed(VideoCodec::H264));
    }
    session.close_clean();
}
