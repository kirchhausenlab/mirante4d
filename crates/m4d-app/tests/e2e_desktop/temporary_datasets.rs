use crate::common::{E2eApp, shared_fixtures};
use m4d_app::AppConfig;
use m4d_testkit::sources::write_synthetic_tiff_stack;
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn wait_for_open(app: &mut E2eApp) {
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        app.step();
        if app.app.session().is_some() {
            app.settle(20);
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "temporary dataset did not auto-open in time: {}",
        app.all_text_joined()
    );
}

#[test]
fn config_isolation_and_recent_remove_button_persist_without_touching_user_config() {
    let fx = shared_fixtures();
    let cfg_dir = tempdir().unwrap();
    let cfg_file = cfg_dir.path().join("settings.json");

    let mut app = E2eApp::with_config(
        1280,
        800,
        AppConfig::default().with_config_path(cfg_file.clone()),
    );
    app.open_package(&fx.multi_2lod);
    app.open_package(&fx.series_4d_4);
    app.app.close_all_tabs();
    app.step();

    assert_eq!(app.app.config.recent_packages.len(), 2);
    let reloaded = AppConfig::load_from(cfg_file.clone());
    assert_eq!(reloaded.recent_packages.len(), 2);

    let remove_btn = app
        .last_accessible
        .iter()
        .find(|(lbl, _)| lbl == "Remove from recent")
        .map(|(_, r)| *r)
        .expect("Remove from recent button");
    app.click_pos(remove_btn.center());
    app.step();

    assert_eq!(app.app.config.recent_packages.len(), 1);
    let reloaded_after = AppConfig::load_from(cfg_file);
    assert_eq!(reloaded_after.recent_packages.len(), 1);
}

#[test]
fn temporary_setup_defaults_optional_name_over_8_channels_auto_open_and_delete_on_close() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("sources");
    std::fs::create_dir_all(&src_dir).unwrap();
    let tif = write_synthetic_tiff_stack(&src_dir, "temp_embryo.tif", 32, 32, 8);

    let mut app = E2eApp::new(1280, 950);
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();

    let dest_rect = app.find_exact_text("Destination").unwrap();
    let dataset_rect = app.find_exact_text("Dataset").unwrap();
    assert!(
        dest_rect.center().y < dataset_rect.center().y,
        "Destination card must appear above Dataset card"
    );
    assert!(app.find_exact_text("Temporary").is_some());
    assert!(app.find_exact_text("Save to folder").is_some());
    assert!(
        app.find_exact_text("Choose destination directory")
            .is_none()
    );
    assert!(app.find_exact_text("Voxel spacing").is_some());

    for _ in 0..9 {
        app.click_exact_text("Add new channel");
        app.step();
    }
    assert!(
        app.find_exact_text("Channels (10)").is_some(),
        "setup wizard must allow more than 8 channel rows, got: {}",
        app.all_text_joined()
    );
    for _ in 0..9 {
        let rm = app
            .last_accessible
            .iter()
            .filter(|(lbl, _)| lbl == "Remove channel")
            .map(|(_, r)| *r)
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("Remove channel button");
        app.click_pos(rm.center());
        app.step();
    }
    assert!(app.find_exact_text("Channels (1)").is_some());

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tif]));
    app.click_exact_text("Files...");
    app.step();

    app.click_exact_text("Process dataset");
    wait_for_open(&mut app);

    assert!(app.app.active_tab_is_temporary());
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "temp_embryo"
    );
    assert!(app.app.config.recent_packages.is_empty());
    assert!(app.find_text_containing("(Temp)").is_some());

    let temp_pkg_path = app.app.session().unwrap().path().to_path_buf();
    let temp_wrapper_dir = temp_pkg_path.parent().unwrap().to_path_buf();
    assert!(temp_pkg_path.is_dir());

    app.drop_file(fx.multi_2lod.clone());
    app.settle(15);
    assert_eq!(app.app.tab_count(), 2);
    assert!(
        temp_pkg_path.is_dir(),
        "temporary package must survive tab parking"
    );

    app.click_exact_text("temp_embryo");
    app.settle(15);
    assert!(app.app.active_tab_is_temporary());

    app.click_accessible("Close temp_embryo");
    app.step();
    assert!(app.app.has_pending_tab_confirm());
    assert!(app.find_exact_text("Temporary dataset").is_some());
    assert!(app.find_exact_text("Save dataset...").is_some());
    app.click_exact_text("Delete & Close");
    app.settle(15);

    assert!(
        !temp_pkg_path.exists() && !temp_wrapper_dir.exists(),
        "temporary package and wrapper must be deleted on close"
    );
}

#[test]
fn promote_temporary_dataset_preserves_annotations_undo_and_records_recent() {
    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("src");
    let save_dir = dir.path().join("saved");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let tif = write_synthetic_tiff_stack(&src_dir, "promote_me.tif", 32, 32, 8);

    let mut app = E2eApp::new(1280, 900);
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tif]));
    app.click_exact_text("Files...");
    app.step();
    app.click_exact_text("Process dataset");
    wait_for_open(&mut app);

    let old_temp_pkg = app.app.session().unwrap().path().to_path_buf();
    let old_temp_wrapper = old_temp_pkg.parent().unwrap().to_path_buf();

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [16.0, 16.0, 4.0], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
    }
    assert!(app.app.session().unwrap().has_undo_or_redo());

    app.click_exact_text("File");
    app.click_exact_text("Save dataset as...");
    app.step();
    assert!(app.app.has_dataset_save_modal());

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(save_dir.clone()));
    app.click_exact_text("Choose directory...");
    app.step();
    app.click_exact_text("Save");
    app.settle(20);

    let promoted_path = save_dir.join("promote_me.m4d");
    assert!(!app.app.active_tab_is_temporary());
    assert!(!app.app.has_dataset_save_modal());
    assert!(promoted_path.is_dir());
    assert!(!old_temp_wrapper.exists());
    assert!(app.app.session().unwrap().has_undo_or_redo());
    assert!(app.app.session().unwrap().annotations().has_unsaved_seg());
    assert_eq!(app.app.config.recent_packages.len(), 1);

    app.app.close_all_tabs();
    let mut reopen = E2eApp::new(1280, 800);
    reopen.open_package(&promoted_path);
    assert_eq!(
        reopen.app.session().unwrap().manifest().dataset_name,
        "promote_me"
    );
}

#[test]
fn unified_close_and_quit_modals_handle_temp_and_annotations_and_dormant_tabs() {
    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("src");
    let save_dir = dir.path().join("saved");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let tif_a = write_synthetic_tiff_stack(&src_dir, "temp_a.tif", 32, 32, 8);
    let tif_b = write_synthetic_tiff_stack(&src_dir, "temp_b.tif", 32, 32, 8);
    let seg_out = dir.path().join("temp_a_seg.sqlite");

    let mut app = E2eApp::new(1280, 900);
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tif_a]));
    app.click_exact_text("Files...");
    app.step();
    app.click_exact_text("Process dataset");
    wait_for_open(&mut app);

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();

    app.click_accessible("Close temp_a");
    app.step();
    assert!(app.find_exact_text("Unsaved work").is_some());
    assert!(app.find_exact_text("Save dataset...").is_some());
    assert!(app.find_exact_text("Save segmentation...").is_some());
    assert!(app.find_exact_text("Discard all & Close").is_some());

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .save_file
        .push_back(Some(seg_out.clone()));
    app.click_exact_text("Save segmentation...");
    app.step();
    app.step();
    assert!(seg_out.exists());
    assert!(
        app.find_exact_text("Temporary dataset").is_some(),
        "after saving seg, modal must remain open for the temporary dataset, got: {}",
        app.all_text_joined()
    );
    assert!(app.find_exact_text("Delete & Close").is_some());

    app.click_exact_text("Save dataset...");
    app.step();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(save_dir.clone()));
    app.click_exact_text("Choose directory...");
    app.step();
    app.click_exact_text("Save");
    app.settle(15);

    assert!(save_dir.join("temp_a.m4d").is_dir());
    assert!(
        app.app.session().is_none(),
        "after saving last remaining item from Close modal, tab must close automatically"
    );

    app.click_exact_text("Set up a new dataset");
    app.step();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tif_b.clone()]));
    app.click_exact_text("Files...");
    app.step();
    app.click_exact_text("Process dataset");
    wait_for_open(&mut app);
    let temp_b1 = app.app.session().unwrap().path().to_path_buf();

    app.click_accessible("New tab");
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tif_b]));
    app.click_exact_text("Files...");
    app.step();
    app.click_exact_text("Process dataset");
    wait_for_open(&mut app);
    let temp_b2 = app.app.session().unwrap().path().to_path_buf();
    let temp_b2_wrapper = temp_b2.parent().unwrap().to_path_buf();
    assert_eq!(app.app.tab_count(), 2);

    app.app.request_quit();
    app.step();
    app.step();
    assert!(app.app.has_pending_tab_confirm());
    assert!(app.find_exact_text("Delete & Quit").is_some());

    let save_buttons: Vec<_> = app
        .last_texts
        .iter()
        .filter(|(t, _)| t == "Save dataset...")
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(save_buttons.len(), 2);
    app.click_pos(save_buttons[0].center());
    app.step();
    app.step();

    let dormant_save_dir = dir.path().join("dormant_saved");
    std::fs::create_dir_all(&dormant_save_dir).unwrap();
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(dormant_save_dir.clone()));
    app.click_exact_text("Choose directory...");
    app.step();
    app.click_exact_text("Save");
    app.step();
    app.step();

    assert!(dormant_save_dir.join("temp_b.m4d").is_dir());
    assert!(!temp_b1.exists());
    assert!(
        app.app.has_pending_tab_confirm() && !app.app.quit_requested,
        "after saving first temp tab during quit, quit modal must remain open for second temp tab"
    );

    app.click_exact_text("Delete & Quit");
    app.step();
    assert!(app.app.quit_requested);
    app.app.close_all_tabs();
    assert!(!temp_b2.exists() && !temp_b2_wrapper.exists());
}
