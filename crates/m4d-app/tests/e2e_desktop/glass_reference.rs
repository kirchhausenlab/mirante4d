use crate::common::{E2eApp, shared_fixtures};
use glam::DVec3;
use m4d_format::{GlassReference, ReferenceAxis};
use m4d_viewer::ReferenceMode;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::Duration;
use tempfile::tempdir;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::Gray16;

fn write_tilted_llsm_tiff(path: &Path, dims: [u32; 3], spacing: [f64; 3], gr: GlassReference) {
    let q_inv = gr.to_rotation_quat().inverse();
    let center = DVec3::new(
        f64::from(dims[0]) * spacing[0] * 0.5,
        f64::from(dims[1]) * spacing[1] * 0.5,
        f64::from(dims[2]) * spacing[2] * 0.5,
    );
    let f = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(f)).unwrap();
    let mut buf = vec![0u16; (dims[0] * dims[1]) as usize];
    for z in 0..dims[2] {
        for y in 0..dims[1] {
            for x in 0..dims[0] {
                let p = DVec3::new(
                    (f64::from(x) + 0.5) * spacing[0],
                    (f64::from(y) + 0.5) * spacing[1],
                    (f64::from(z) + 0.5) * spacing[2],
                ) - center;
                buf[(y * dims[0] + x) as usize] = if (q_inv * p).z.abs() <= 3.0 {
                    600 + ((x + y + z) % 100) as u16
                } else {
                    0
                };
            }
        }
        enc.write_image::<Gray16>(dims[0], dims[1], &buf).unwrap();
    }
}

fn type_text_and_enter(app: &mut E2eApp, text: &str) {
    for ch in text.chars() {
        app.step_events(
            vec![egui::Event::Text(ch.to_string())],
            egui::Modifiers::NONE,
        );
    }
    app.key_tap(egui::Key::Enter, egui::Modifiers::NONE);
    app.step();
}

#[test]
fn import_auto_detect_invalidation_viewer_toggle_and_settings_override() {
    let dir = tempdir().unwrap();
    let tif = dir.path().join("llsm_tilted.tif");
    let expected = GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: 31.8,
        flip_z: false,
    };
    write_tilted_llsm_tiff(&tif, [96, 24, 64], [0.104, 0.104, 0.300], expected);

    let mut app = E2eApp::new(1280, 1000);
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();
    app.drop_file(tif);
    app.step();

    app.click_exact_text("Known");
    app.step();

    let find_spacing_drag = |app: &E2eApp, axis_name: &str| {
        let want = format!("Physical voxel spacing along {axis_name}");
        app.last_accessible_nodes
            .iter()
            .find(|(_, _, desc, _)| desc.as_deref() == Some(want.as_str()))
            .map(|(_, _, _, r)| *r)
            .unwrap_or_else(|| panic!("missing spacing drag for {axis_name}"))
    };

    for (axis_name, val) in [("X", "0.104"), ("Y", "0.104"), ("Z", "0.3")] {
        let rect = find_spacing_drag(&app, axis_name);
        app.click_pos(rect.center());
        app.step();
        type_text_and_enter(&mut app, val);
    }

    app.click_exact_text("Auto-detect");
    for _ in 0..80 {
        app.step();
        if app.find_exact_text("Flip Z").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let flip_z_r = app
        .find_exact_text("Flip Z")
        .expect("Auto-detect must populate glass reference controls");

    let row_axis_rect = |lbl: &str| {
        app.last_texts
            .iter()
            .find(|(t, r)| t == lbl && (r.center().y - flip_z_r.center().y).abs() < 14.0)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("missing axis button {lbl} on glass reference row"))
    };
    let rx = row_axis_rect("X");
    let ry = row_axis_rect("Y");
    let rz = row_axis_rect("Z");
    assert!(
        rx.right() < ry.left() && ry.right() < rz.left() && rz.right() < flip_z_r.left(),
        "glass reference controls must render left-to-right X Y Z ... Flip Z: x={rx:?} y={ry:?} z={rz:?} flip={flip_z_r:?}"
    );

    let unit_rect = app.find_exact_text("µm").expect("spacing unit combo");
    app.click_pos(unit_rect.center());
    app.step();
    app.click_exact_text("nm");
    app.step();
    assert!(
        app.find_exact_text("Flip Z").is_some(),
        "switching spacing unit µm -> nm must not falsely clear auto-detected glass reference"
    );
    let nm_rect = app.find_exact_text("nm").expect("nm spacing unit combo");
    app.click_pos(nm_rect.center());
    app.step();
    app.click_exact_text("µm");
    app.step();
    assert!(
        app.find_exact_text("Flip Z").is_some(),
        "switching spacing unit nm -> µm must not falsely clear auto-detected glass reference"
    );

    let z_drag = find_spacing_drag(&app, "Z");
    app.click_pos(z_drag.center());
    app.step();
    type_text_and_enter(&mut app, "0.4");
    assert!(
        app.find_exact_text("Flip Z").is_none(),
        "editing voxel spacing must invalidate and clear auto-detected glass reference"
    );

    let z_drag = find_spacing_drag(&app, "Z");
    app.click_pos(z_drag.center());
    app.step();
    type_text_and_enter(&mut app, "0.3");

    app.click_exact_text("Auto-detect");
    for _ in 0..80 {
        app.step();
        if app.find_exact_text("Flip Z").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.find_exact_text("Flip Z").is_some());

    let find_pad_chk = |app: &E2eApp| {
        app.last_accessible_nodes
            .iter()
            .find(|(_, _, desc, _)| {
                desc.as_deref() == Some("Mask out voxels with this detected padding value")
            })
            .map(|(_, _, _, r)| *r)
            .expect("detected padding checkbox")
    };
    let pad_chk = find_pad_chk(&app);
    app.click_pos(pad_chk.center());
    app.step();
    app.step();
    assert!(
        app.find_exact_text("Flip Z").is_none(),
        "changing Channel 1 background mask must clear auto-detected glass reference"
    );

    let pad_chk = find_pad_chk(&app);
    app.click_pos(pad_chk.center());
    app.step();
    app.click_exact_text("Auto-detect");
    for _ in 0..80 {
        app.step();
        if app.find_exact_text("Flip Z").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.find_exact_text("Flip Z").is_some());

    app.click_exact_text("Process dataset");
    for _ in 0..200 {
        app.step();
        if app.app.session().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        app.app.session().is_some(),
        "packaged temporary dataset should auto-open"
    );
    app.settle(20);

    let pkg_gr = app
        .app
        .session()
        .unwrap()
        .manifest()
        .glass_reference
        .expect("manifest must persist auto-detected glass_reference");
    assert_eq!(pkg_gr.axis, ReferenceAxis::Y);
    assert!(
        (pkg_gr.angle_deg - 31.8).abs() < 0.6,
        "expected ~31.8 deg, got {pkg_gr:?} (spacing={:?})",
        app.app
            .session()
            .unwrap()
            .manifest()
            .voxel_spacing_micrometers
    );
    assert_eq!(
        app.app.session().unwrap().state().reference_mode,
        ReferenceMode::Stage
    );

    let help_r = app.find_exact_text("Help").expect("Help");
    let stage_r = app.find_exact_text("Stage").expect("Stage toggle");
    let reset_r = app.find_exact_text("Reset View").expect("Reset View");
    assert!(
        help_r.right() < stage_r.left() && stage_r.right() < reset_r.left(),
        "Stage/Glass toggle must sit between Help and Reset View"
    );

    app.click_exact_text("Stage");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().reference_mode,
        ReferenceMode::Glass
    );
    assert!(app.find_exact_text("Glass").is_some());
    assert!(
        (app.find_exact_text("Reset View").unwrap().left() - reset_r.left()).abs() < 0.5,
        "toggling Stage -> Glass must not shift Reset View"
    );
    let q_glass = pkg_gr.to_rotation_quat();
    assert!(
        (app.app
            .session()
            .unwrap()
            .state()
            .slices
            .rotation()
            .dot(q_glass)
            .abs()
            - 1.0)
            .abs()
            < 1e-12
    );

    app.click_exact_text("Settings");
    app.step();
    let settings_x = app
        .last_texts
        .iter()
        .find(|(t, r)| t == "X" && r.left() > 900.0)
        .map(|(_, r)| *r)
        .expect("Settings Rotation axis X");
    let settings_y = app
        .last_texts
        .iter()
        .find(|(t, r)| t == "Y" && (r.center().y - settings_x.center().y).abs() < 10.0)
        .map(|(_, r)| *r)
        .expect("Settings Rotation axis Y");
    let settings_z = app
        .last_texts
        .iter()
        .find(|(t, r)| t == "Z" && (r.center().y - settings_x.center().y).abs() < 10.0)
        .map(|(_, r)| *r)
        .expect("Settings Rotation axis Z");
    assert!(
        settings_x.right() < settings_y.left() && settings_y.right() < settings_z.left(),
        "Settings axis buttons must render left-to-right X Y Z"
    );

    app.click_pos(settings_x.center());
    app.step();
    app.click_exact_text("Flip Z");
    app.step();
    let overridden = app.app.session().unwrap().state().glass_reference.unwrap();
    assert_eq!(overridden.axis, ReferenceAxis::X);
    assert!(overridden.flip_z);
    assert!(
        (app.app
            .session()
            .unwrap()
            .state()
            .slices
            .rotation()
            .dot(overridden.to_rotation_quat())
            .abs()
            - 1.0)
            .abs()
            < 1e-12
    );

    app.click_exact_text("Reset");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().glass_reference,
        Some(pkg_gr)
    );
}

#[test]
fn unmasked_dataset_disables_top_bar_toggle_until_configured_in_settings() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 960);
    app.open_package(&fx.multi_2lod);

    assert_eq!(app.app.session().unwrap().state().glass_reference, None);
    let stage_node = app
        .last_accessible_nodes
        .iter()
        .find(|(_, lbl, _, _)| lbl.as_deref() == Some("Stage"))
        .expect("disabled Stage button");
    assert!(
        stage_node
            .2
            .as_deref()
            .is_some_and(|d| d.contains("Settings")),
        "disabled Stage tooltip must point to Settings: {:?}",
        stage_node.2
    );
    app.click_pos(stage_node.3.center());
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().reference_mode,
        ReferenceMode::Stage
    );

    app.click_exact_text("Settings");
    app.step();
    app.click_exact_text("Set glass reference");
    app.step();
    assert!(app.app.session().unwrap().state().glass_reference.is_some());

    app.click_exact_text("Stage");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().reference_mode,
        ReferenceMode::Glass
    );
    assert!(app.find_exact_text("Glass").is_some());

    app.click_exact_text("Clear");
    app.step();
    assert_eq!(app.app.session().unwrap().state().glass_reference, None);
    assert_eq!(
        app.app.session().unwrap().state().reference_mode,
        ReferenceMode::Stage
    );
}
