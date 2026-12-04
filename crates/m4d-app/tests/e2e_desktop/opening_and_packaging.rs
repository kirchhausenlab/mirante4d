use crate::common::{E2eApp, shared_fixtures};
use m4d_testkit::packages::build_4d_series_pkg;
use m4d_testkit::sources::write_synthetic_tiff_stack;
use m4d_viewer::{MemoryBudgets, PanelKind, ViewerCommand};
use std::time::Duration;
use tempfile::tempdir;

#[test]
fn dataset_opening_preview_dialog_drop_cancel_guard_and_dirty_close_discard() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.step();

    app.drop_file(fx.multi_2lod.clone());
    assert!(app.app.session().is_none());
    assert!(app.find_text_containing("Multi2Lod").is_some());
    assert!(app.find_exact_text("Load dataset").is_some());
    app.click_exact_text("Back");
    assert!(app.find_exact_text("Load dataset").is_none());

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .open_package
        .push_back(Some(fx.multi_2lod.clone()));
    app.click_exact_text("Open a dataset");
    app.step();
    app.click_exact_text("Load dataset");
    app.settle(25);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );

    app.drop_file(fx.series_4d_4.clone());
    app.settle(20);
    assert_eq!(app.app.tab_count(), 2);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Series4D"
    );

    app.click_exact_text("File");
    app.click_exact_text("Close tab");
    app.settle(20);
    assert_eq!(app.app.tab_count(), 1);
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    app.click_exact_text("File");
    app.click_exact_text("Close tab");
    app.step();
    app.click_exact_text("Discard");
    app.step();
    assert!(app.app.session().is_none());
}

#[test]
fn package_opening_rejections_report_errors_without_opening_viewer() {
    let dir = tempdir().unwrap();
    let mut app = E2eApp::new(1280, 800);
    app.step();

    let empty_dir = dir.path().join("empty.m4d");
    std::fs::create_dir_all(&empty_dir).unwrap();
    app.drop_file(empty_dir);
    assert!(app.app.session().is_none() && app.find_exact_text("Load dataset").is_none());

    let bad_json_dir = dir.path().join("bad_manifest.m4d");
    std::fs::create_dir_all(&bad_json_dir).unwrap();
    std::fs::write(bad_json_dir.join("manifest.json"), b"{ not valid json").unwrap();
    app.drop_file(bad_json_dir);
    assert!(app.app.session().is_none() && app.find_exact_text("Load dataset").is_none());

    let trunc_pkg = build_4d_series_pkg(dir.path(), 1);
    std::fs::write(trunc_pkg.join("index.bin"), b"corrupt").unwrap();
    assert!(app.app.open_package(app.gpu, &trunc_pkg).is_err());
    assert!(app.app.session().is_none());
}

#[test]
fn tiff_setup_preflight_package_open_and_survives_source_removal() {
    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("sources");
    let out_dir = dir.path().join("packages");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();

    let tif_path = write_synthetic_tiff_stack(&src_dir, "checker.tif", 64, 64, 8);

    let mut app = E2eApp::new(1280, 800);
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_file
        .push_back(Some(tif_path.clone()));
    app.click_exact_text("File...");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(out_dir.clone()));
    app.click_exact_text("Choose destination directory");
    app.step();

    assert!(app.find_text_containing("64×64×8").is_some());

    app.click_exact_text("Process dataset");
    let mut opened = false;
    for _ in 0..160 {
        app.step();
        if app.app.session().is_some() {
            opened = true;
            break;
        }
        if app.find_exact_text("Open dataset").is_some() {
            app.click_exact_text("Open dataset");
            opened = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        opened,
        "packaging wizard did not complete: {}",
        app.all_text_joined()
    );
    app.settle(30);
    let pkg_path = app.app.session().unwrap().path().to_path_buf();

    let (w, h, xy_px) = app.read_panel_rgba8(PanelKind::Xy);
    let (mut bright, mut dark) = (0usize, 0usize);
    for y in (h / 4)..(3 * h / 4) {
        for x in (w / 4)..(3 * w / 4) {
            let idx = (y * w + x) as usize * 4;
            let lum = u16::from(xy_px[idx]) + u16::from(xy_px[idx + 1]) + u16::from(xy_px[idx + 2]);
            if lum > 300 {
                bright += 1;
            } else if lum < 120 {
                dark += 1;
            }
        }
    }
    assert!(bright > 100 && dark > 100);

    app.app.close_package();
    app.step();
    std::fs::remove_file(&tif_path).unwrap();

    app.open_package(&pkg_path);
    let (_, _, reopened_xy) = app.read_panel_rgba8(PanelKind::Xy);
    assert_eq!(xy_px, reopened_xy);
}

#[test]
fn live_memory_budgets_and_automatic_restore() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetBudgets {
            ram_bytes: 512 * 1024 * 1024,
            vram_bytes: 256 * 1024 * 1024,
        });
    app.settle(10);
    assert_eq!(
        app.app.session().unwrap().state().budgets,
        MemoryBudgets {
            ram_bytes: 512 * 1024 * 1024,
            vram_bytes: 256 * 1024 * 1024,
        }
    );

    app.click_exact_text("Settings");
    app.step();
    app.click_exact_text("Automatic");
    app.settle(10);
    assert!(app.app.config.auto_memory);

    let (_, _, vol_px) = app.read_panel_rgba8(PanelKind::Volume3D);
    let lit = vol_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 30 || p[1] > 30 || p[2] > 30)
        .count();
    assert!(lit > 300);
}
