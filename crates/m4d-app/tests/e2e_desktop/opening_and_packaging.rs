use crate::common::{E2eApp, shared_fixtures};
use m4d_app::AppConfig;
use m4d_testkit::packages::build_4d_series_pkg;
use m4d_testkit::sources::write_synthetic_tiff_stack;
use m4d_viewer::{MemoryBudgets, PanelKind, ViewerCommand};
use std::path::PathBuf;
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
    assert!(
        app.find_exact_text("Drop a .m4d dataset here, or click to browse")
            .is_some()
    );
    app.click_exact_text("Drop a .m4d dataset here, or click to browse");
    app.step();
    assert!(app.find_text_containing("Multi2Lod").is_some());
    assert!(app.find_exact_text("Clear").is_some());
    app.click_exact_text("Clear");
    app.step();
    assert!(app.find_exact_text("Load dataset").is_none());
    app.drop_file(fx.multi_2lod.clone());
    assert!(app.find_exact_text("Load dataset").is_some());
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
    app.click_exact_text("Save to folder");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tif_path.clone()]));
    app.click_exact_text("Files...");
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
    app.settle(200);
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

#[test]
fn drag_and_drop_upload_on_open_and_setup_screens() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let src_dir = dir.path().join("sources");
    std::fs::create_dir_all(&src_dir).unwrap();
    let tif_a = write_synthetic_tiff_stack(&src_dir, "alpha.tif", 32, 32, 4);
    let tif_b = write_synthetic_tiff_stack(&src_dir, "beta.tif", 32, 32, 4);
    let tif_c = write_synthetic_tiff_stack(&src_dir, "gamma.tif", 32, 32, 4);

    let mut app = E2eApp::new(1280, 800);
    app.step();

    app.click_exact_text("Open a dataset");
    app.step();
    assert!(
        app.find_exact_text("Drop a .m4d dataset here, or click to browse")
            .is_some()
    );

    app.drop_file(fx.multi_2lod.clone());
    assert!(app.find_text_containing("Multi2Lod").is_some());
    assert!(app.find_exact_text("Load dataset").is_some());

    app.drop_files(vec![fx.multi_2lod.clone(), fx.series_4d_4.clone()]);
    assert!(
        app.find_exact_text("Drop one .m4d dataset at a time")
            .is_some()
    );
    assert!(app.find_exact_text("Load dataset").is_none());

    app.drop_file(fx.multi_2lod.clone());
    assert!(app.find_exact_text("Load dataset").is_some());

    app.drop_file(src_dir.clone());
    assert!(app.find_exact_text("Drop a .m4d dataset folder").is_some());
    assert!(app.find_exact_text("Load dataset").is_none());

    app.drop_file(fx.multi_2lod.clone());
    assert!(app.find_text_containing("Multi2Lod").is_some());
    assert!(app.find_exact_text("Load dataset").is_some());
    app.click_exact_text("Back");
    app.step();

    app.click_exact_text("Set up a new dataset");
    app.step();
    assert!(
        app.find_exact_text("Drop files or a folder here, or click to browse")
            .is_some()
    );

    app.drop_files(vec![fx.multi_2lod.clone(), fx.series_4d_4.clone()]);
    assert!(
        app.find_exact_text("Drop one .m4d dataset at a time")
            .is_some()
    );

    app.drop_files(vec![tif_b.clone(), tif_a.clone()]);
    assert!(
        app.find_text_containing("2 files (alpha.tif, beta.tif)")
            .is_some(),
        "multi-file drop must populate channel in natural order, got: {}",
        app.all_text_joined()
    );
    assert!(
        app.find_text_containing("32×32×4  ·  T=2  ·  C=1  ·  2 files")
            .is_some(),
        "inspection line must report timepoints and file count, got: {}",
        app.all_text_joined()
    );
    app.click_exact_text("Clear");
    app.step();
    assert!(
        app.find_exact_text("Drop files or a folder here, or click to browse")
            .is_some()
    );

    app.click_exact_text("Add new channel");
    app.step();
    let drop_rects: Vec<_> = app
        .last_texts
        .iter()
        .filter(|(t, _)| t == "Drop files or a folder here, or click to browse")
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(drop_rects.len(), 2);
    let ch2_rect = if drop_rects[0].center().y < drop_rects[1].center().y {
        drop_rects[1]
    } else {
        drop_rects[0]
    };
    app.drop_file_at(ch2_rect.center(), tif_b.clone());
    assert!(app.find_text_containing("beta.tif").is_some());
    assert!(
        app.find_exact_text("Drop files or a folder here, or click to browse")
            .is_some()
    );

    app.leave_pointer();
    app.drop_file(tif_a.clone());
    assert!(app.find_text_containing("alpha.tif").is_some());
    assert!(app.find_text_containing("beta.tif").is_some());
    assert!(
        app.find_exact_text("Drop files or a folder here, or click to browse")
            .is_none()
    );

    app.leave_pointer();
    app.drop_file(tif_c.clone());
    assert!(app.find_text_containing("alpha.tif").is_some());
    assert!(app.find_text_containing("gamma.tif").is_some());
    assert!(app.find_text_containing("beta.tif").is_none());

    app.click_exact_text("Clear");
    app.step();
    assert!(app.find_text_containing("alpha.tif").is_none());
    assert!(app.find_text_containing("gamma.tif").is_some());
}

#[test]
fn start_page_recent_datasets_shows_at_least_six_rows_without_footer_overlap() {
    let mut cfg = AppConfig::default();
    let long_name = format!("{}.m4d", "very_long_dataset_name_segment_".repeat(6));
    cfg.recent_packages
        .push(PathBuf::from(format!("/data/experiments/{long_name}")));
    for i in 1..8 {
        cfg.recent_packages
            .push(PathBuf::from(format!("/data/experiments/recent_{i}.m4d")));
    }

    let mut app = E2eApp::with_config(1280, 800, cfg);
    app.step();
    app.step();

    let gpu_label = format!(
        "{} ({:?})",
        app.gpu.capabilities.adapter_name, app.gpu.capabilities.backend
    );
    let (footer_rect, _) = app
        .find_unclipped_exact_text(&gpu_label)
        .expect("GPU footer must be visible");

    let (first_load_rect, first_load_clip) = app
        .find_unclipped_exact_text("Load")
        .expect("Load button on long-name row must remain unclipped");
    assert!(
        first_load_rect.right() <= first_load_clip.right() + 0.5
            && first_load_rect.bottom() <= first_load_clip.bottom() + 0.5
    );

    let mut list_center = first_load_rect.center();
    for i in 1..6 {
        let label = format!("recent_{i}.m4d");
        let (rect, clip) = app
            .find_unclipped_exact_text(&label)
            .unwrap_or_else(|| panic!("{label} should be visibly rendered without scrolling"));
        assert!(
            rect.top() >= clip.top() - 0.5
                && rect.bottom() <= clip.bottom() + 0.5
                && clip.bottom() <= footer_rect.top(),
            "{label} rect={rect:?} clip={clip:?} footer={footer_rect:?}"
        );
        if i == 3 {
            list_center = rect.center();
        }
    }
    assert!(
        app.find_unclipped_exact_text("recent_7.m4d").is_none(),
        "recent_7.m4d should start below the 6-row viewport"
    );

    for _ in 0..8 {
        app.wheel(list_center, -4.0, egui::Modifiers::NONE);
    }
    assert!(
        app.find_unclipped_exact_text("recent_7.m4d").is_some(),
        "scrolling recent list should reveal recent_7.m4d"
    );

    app.resize(800, 600);
    app.click_accessible("Memory settings");
    app.step();
    app.step();
    let (footer_rect_small, _) = app
        .find_unclipped_exact_text(&gpu_label)
        .expect("GPU footer must remain visible on 800x600 with settings open");
    assert!(
        app.find_unclipped_exact_text("Set up a new dataset")
            .is_some()
            && app.find_unclipped_exact_text("Open a dataset").is_some(),
        "action cards must not be clipped on 800x600 with Memory settings open"
    );
    let (r_small, clip_small) = app
        .find_unclipped_exact_text("recent_7.m4d")
        .or_else(|| app.find_unclipped_exact_text("recent_1.m4d"))
        .expect("recent datasets must remain visible on 800x600 with settings popup");
    assert!(
        r_small.bottom() <= clip_small.bottom() + 0.5
            && clip_small.bottom() <= footer_rect_small.top() + 0.5
    );

    let mut short_cfg = AppConfig::default();
    short_cfg
        .recent_packages
        .push(PathBuf::from("/data/short_a.m4d"));
    short_cfg
        .recent_packages
        .push(PathBuf::from("/data/short_b.m4d"));
    let mut short_app = E2eApp::with_config(1280, 800, short_cfg);
    short_app.step();
    short_app.step();
    let (_, clip_a) = short_app
        .find_unclipped_exact_text("short_a.m4d")
        .expect("short_a.m4d visible");
    let (_, clip_b) = short_app
        .find_unclipped_exact_text("short_b.m4d")
        .expect("short_b.m4d visible");
    assert!(
        clip_a.height() < 90.0 && clip_b.height() < 90.0,
        "2-item recent list should auto-shrink tightly (got clip height {})",
        clip_a.height()
    );
}

#[test]
fn initial_package_arg_filters_launch_flags_and_respects_double_dash() {
    assert_eq!(
        m4d_app::initial_package_path_from_args([] as [&str; 0]),
        None
    );
    assert_eq!(m4d_app::initial_package_path_from_args(["mirante4d"]), None);
    assert_eq!(
        m4d_app::initial_package_path_from_args([
            "mirante4d",
            "-psn_0_98765",
            "-NSDocumentRevisionsDebugMode",
            "YES",
        ]),
        None
    );
    assert_eq!(
        m4d_app::initial_package_path_from_args([
            "mirante4d",
            "",
            "-psn_0_98765",
            "-NSDocumentRevisionsDebugMode",
            "YES",
            "/datasets/sample.m4d",
        ]),
        Some(PathBuf::from("/datasets/sample.m4d"))
    );
    assert_eq!(
        m4d_app::initial_package_path_from_args([
            "mirante4d",
            "-AppleLanguages",
            "(en)",
            "/datasets/lang.m4d",
        ]),
        Some(PathBuf::from("/datasets/lang.m4d"))
    );
    assert_eq!(
        m4d_app::initial_package_path_from_args(["mirante4d", "--", "-dash-name.m4d"]),
        Some(PathBuf::from("-dash-name.m4d"))
    );
}

#[test]
fn multi_file_channel_pick_and_drop_from_shared_folder_packages_and_opens() {
    let dir = tempdir().unwrap();
    let shared_dir = dir.path().join("mixed_experiment");
    std::fs::create_dir_all(&shared_dir).unwrap();

    let ch1_t1 = write_synthetic_tiff_stack(&shared_dir, "embryo_t1.tif", 32, 32, 4);
    let ch1_t2 = write_synthetic_tiff_stack(&shared_dir, "embryo_t2.tif", 32, 32, 4);
    let ch1_t10 = write_synthetic_tiff_stack(&shared_dir, "embryo_t10.tif", 32, 32, 4);
    let ch2_t1 = write_synthetic_tiff_stack(&shared_dir, "nuclei_t1.tif", 32, 32, 4);
    let ch2_t2 = write_synthetic_tiff_stack(&shared_dir, "nuclei_t2.tif", 32, 32, 4);
    let ch2_t10 = write_synthetic_tiff_stack(&shared_dir, "nuclei_t10.tif", 32, 32, 4);
    let _unrelated = write_synthetic_tiff_stack(&shared_dir, "unrelated.tif", 16, 16, 2);

    let mut app = E2eApp::new(1280, 960);
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![ch1_t10, ch1_t2, ch1_t1]));
    app.click_exact_text("Files...");
    app.step();
    assert!(
        app.find_text_containing("3 files (embryo_t1.tif \u{2026} embryo_t10.tif)")
            .is_some(),
        "Files... must naturally sort multi-file picks, got: {}",
        app.all_text_joined()
    );
    assert!(
        app.find_text_containing("32×32×4  ·  T=3  ·  C=1  ·  3 files")
            .is_some()
    );

    app.click_exact_text("Add new channel");
    app.step();
    let ch2_drop = app
        .find_exact_text("Drop files or a folder here, or click to browse")
        .expect("channel 2 drop zone must be visible");
    app.drop_files_at(ch2_drop.center(), vec![ch2_t10, ch2_t1, ch2_t2]);
    assert!(
        app.find_text_containing("3 files (nuclei_t1.tif \u{2026} nuclei_t10.tif)")
            .is_some(),
        "dropping multiple files on channel 2 must sort naturally, got: {}",
        app.all_text_joined()
    );
    assert!(
        app.find_text_containing("Channels: 2  ·  Dimensions: 32×32×4  ·  Timepoints: 3")
            .is_some(),
        "review card must summarize both 3-timepoint multi-file channels, got: {}",
        app.all_text_joined()
    );

    app.click_exact_text("Process dataset");
    let mut opened = false;
    for _ in 0..200 {
        app.step();
        if app.app.session().is_some() {
            opened = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(opened, "multi-file dataset did not package and auto-open");
    app.settle(120);

    let session = app.app.session().unwrap();
    assert_eq!(session.manifest().dataset_name, "embryo");
    assert_eq!(session.manifest().channels.len(), 2);
    assert_eq!(session.manifest().channels[0].label, "Channel 1");
    assert_eq!(session.manifest().channels[1].label, "Channel 2");
    assert_eq!(session.manifest().timepoint_count, 3);
    assert_eq!(session.manifest().dimensions_xyz, [32, 32, 4]);

    let (_, _, xy_px) = app.read_panel_rgba8(PanelKind::Xy);
    let lit = xy_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 30 || p[1] > 30 || p[2] > 30)
        .count();
    assert!(
        lit > 100,
        "expected lit XY pixels > 100, got lit={lit}, pending_residency={}, needs_repaint={}",
        app.app.has_pending_residency_work(),
        app.app.needs_repaint()
    );
}
