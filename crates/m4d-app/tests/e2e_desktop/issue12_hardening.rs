use crate::common::{E2eApp, shared_fixtures, shared_gpu};
use egui::{Key, Modifiers};
use m4d_annotations::LabelChunkKey;
use m4d_testkit::sources::write_synthetic_ome_tiff;
use m4d_viewer::{ActiveTool, ChannelSelection, SegToolKind, ViewerCommand};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_p = entry.path();
        let dst_p = dst.join(entry.file_name());
        if src_p.is_dir() {
            copy_dir_recursive(&src_p, &dst_p);
        } else {
            std::fs::copy(&src_p, &dst_p).unwrap();
        }
    }
}

#[test]
fn tab_double_failure_fallback_and_resume_manifest_validation() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let pkg_a = dir.path().join("pkg_a.m4d");
    let pkg_b = dir.path().join("pkg_b.m4d");
    copy_dir_recursive(&fx.series_4d_4, &pkg_a);
    copy_dir_recursive(&fx.multi_2lod, &pkg_b);

    let mut app = E2eApp::new(1280, 800);
    app.open_package(&pkg_a);
    app.settle(5);
    app.app.request_open_in_new_tab(shared_gpu(), &pkg_b);
    app.settle(5);
    assert_eq!(app.app.tab_count(), 2);
    assert_eq!(app.app.active_tab_index(), 1);

    std::fs::remove_file(pkg_a.join("index.bin")).unwrap();
    std::fs::remove_file(pkg_b.join("index.bin")).unwrap();

    app.app.request_switch_tab(shared_gpu(), 0);
    app.step();
    assert!(app.app.session().is_none());
    assert!(
        app.find_exact_text("Open a dataset").is_some(),
        "double activation failure must fall back to a Start tab, got: {}",
        app.all_text_joined()
    );
    assert!(
        app.find_text_containing("index.bin").is_some()
            || app.find_text_containing("No such file").is_some()
            || app.find_text_containing("failed").is_some(),
        "fallback Start tab must display visible error, got: {}",
        app.all_text_joined()
    );

    app.app.close_all_tabs();
    app.step();

    let pkg_c1 = dir.path().join("pkg_c1.m4d");
    let pkg_c2 = dir.path().join("pkg_c2.m4d");
    copy_dir_recursive(&fx.series_4d_4, &pkg_c1);
    copy_dir_recursive(&fx.multi_2lod, &pkg_c2);

    app.open_package(&pkg_c1);
    app.settle(5);
    app.app.request_open_in_new_tab(shared_gpu(), &pkg_c2);
    app.settle(5);
    assert_eq!(app.app.active_tab_index(), 1);

    std::fs::remove_dir_all(&pkg_c1).unwrap();
    copy_dir_recursive(&pkg_c2, &pkg_c1);

    app.app.request_switch_tab(shared_gpu(), 0);
    app.step();
    app.step();
    assert_eq!(app.app.active_tab_index(), 1);
    assert!(app.app.session().is_some());
    assert!(
        app.find_text_containing("Package on disk changed while tab was inactive")
            .is_some(),
        "resume must reject changed manifest with visible error, got: {}",
        app.all_text_joined()
    );
}

#[test]
fn import_wizard_blocks_open_tab_overwrite_and_resets_confirm_on_dest_change() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let pkg_open = dir.path().join("open_target.m4d");
    let pkg_other = dir.path().join("other_existing.m4d");
    copy_dir_recursive(&fx.series_4d_4, &pkg_open);
    copy_dir_recursive(&fx.series_4d_4, &pkg_other);
    let tiff_path = dir.path().join("sample.ome.tif");
    write_synthetic_ome_tiff(&tiff_path, 16, 16, 8, 1, 1);

    let mut app = E2eApp::new(1280, 1100);
    app.open_package(&pkg_open);
    app.settle(5);

    app.app.request_new_tab(shared_gpu());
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
        .push_back(Some(vec![tiff_path]));
    app.click_exact_text("Files...");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(dir.path().to_path_buf()));
    app.click_exact_text("Choose destination directory");
    app.step();

    let pkg_name_pos = app.find_exact_text("Package name").unwrap();
    let edit_pos = egui::pos2(pkg_name_pos.right() + 60.0, pkg_name_pos.center().y);
    app.click_pos(edit_pos);
    app.key_tap(Key::A, Modifiers::COMMAND);
    app.step_events(
        vec![egui::Event::Text("open_target.m4d".to_string())],
        Modifiers::NONE,
    );
    app.step();

    assert!(
        app.find_text_containing("Cannot overwrite a dataset currently open in another tab")
            .is_some(),
        "wizard must block overwriting an open/parked tab package, got: {}",
        app.all_text_joined()
    );
    app.click_exact_text("Overwrite and process dataset");
    app.step();
    assert!(!app.app.active_tab_is_preprocessing());

    app.click_pos(edit_pos);
    app.key_tap(Key::A, Modifiers::COMMAND);
    app.step_events(
        vec![egui::Event::Text("other_existing.m4d".to_string())],
        Modifiers::NONE,
    );
    app.step();
    assert!(
        app.find_text_containing("Confirm destructive overwrite")
            .is_some()
    );
    let chk = app
        .find_text_containing("Confirm destructive overwrite")
        .unwrap()
        .1
        .center();
    app.click_pos(chk);
    app.step();

    let alt_dir = dir.path().join("alt_dest");
    std::fs::create_dir_all(&alt_dir).unwrap();
    copy_dir_recursive(&fx.series_4d_4, &alt_dir.join("other_existing.m4d"));
    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(alt_dir));
    app.click_exact_text("Choose destination directory");
    app.step();

    app.click_exact_text("Overwrite and process dataset");
    app.step();
    assert!(
        !app.app.active_tab_is_preprocessing(),
        "changing destination dir must reset confirm_overwrite so processing stays blocked"
    );
}

#[test]
fn import_wizard_pending_warnings_guards_and_decline_preserves_overwrite() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let tiff_path = dir.path().join("wide_u16.ome.tif");
    write_synthetic_ome_tiff(&tiff_path, 16, 16, 8, 1, 1);
    let overwrite_dst = dir.path().join("existing_warn.m4d");
    copy_dir_recursive(&fx.series_4d_4, &overwrite_dst);

    let mut app = E2eApp::new(1280, 1100);
    app.step();
    app.click_exact_text("Set up a new dataset");
    app.step();
    app.click_exact_text("Save to folder");
    app.step();

    app.click_exact_text("8-bit");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .import_files
        .push_back(Some(vec![tiff_path]));
    app.click_exact_text("Files...");
    app.step();

    app.dialogs
        .queue
        .lock()
        .unwrap()
        .folder
        .push_back(Some(dir.path().to_path_buf()));
    app.click_exact_text("Choose destination directory");
    app.step();

    let pkg_name_pos = app.find_exact_text("Package name").unwrap();
    let edit_pos = egui::pos2(pkg_name_pos.right() + 60.0, pkg_name_pos.center().y);
    app.click_pos(edit_pos);
    app.key_tap(Key::A, Modifiers::COMMAND);
    app.step_events(
        vec![egui::Event::Text("existing_warn.m4d".to_string())],
        Modifiers::NONE,
    );
    app.step();

    let chk = app
        .find_text_containing("Confirm destructive overwrite")
        .unwrap()
        .1
        .center();
    app.click_pos(chk);
    app.step();

    app.click_exact_text("Overwrite and process dataset");
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        app.step();
        if app.find_exact_text("Review packaging warnings").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        app.find_exact_text("Review packaging warnings").is_some(),
        "8-bit quantization of wide u16 must trigger pending warnings, got: {}",
        app.all_text_joined()
    );

    app.click_exact_text("Back");
    app.step();
    assert!(
        app.find_exact_text("Review packaging warnings").is_some(),
        "Back must be disabled while pending_warnings is active"
    );

    app.app.request_quit();
    app.step();
    app.step();
    assert!(
        app.find_exact_text("Unreviewed package warnings").is_some(),
        "request_quit while pending_warnings is active must ask confirmation, got: {}",
        app.all_text_joined()
    );
    app.click_exact_text("Cancel");
    app.step();
    assert!(app.find_exact_text("Review packaging warnings").is_some());

    app.click_exact_text("Decline");
    app.step();
    assert!(app.find_exact_text("Review packaging warnings").is_none());
    assert!(
        overwrite_dst.exists(),
        "Decline after overwriting an existing destination must NOT delete the directory"
    );

    let fresh_dst = dir.path().join("fresh_warn.m4d");
    assert!(!fresh_dst.exists());
    let pkg_name_pos = app.find_exact_text("Package name").unwrap();
    let edit_pos = egui::pos2(pkg_name_pos.right() + 60.0, pkg_name_pos.center().y);
    app.click_pos(edit_pos);
    app.key_tap(Key::A, Modifiers::COMMAND);
    app.step_events(
        vec![egui::Event::Text("fresh_warn.m4d".to_string())],
        Modifiers::NONE,
    );
    app.step();

    app.click_exact_text("Process dataset");
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        app.step();
        if app.find_exact_text("Review packaging warnings").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(app.find_exact_text("Review packaging warnings").is_some());
    assert!(fresh_dst.exists());

    app.click_exact_text("Decline");
    app.step();
    assert!(
        !fresh_dst.exists(),
        "Decline on a newly created package must remove the unapproved directory"
    );
}

#[test]
fn blocking_modals_isolate_viewer_vr_escape_channel_binding_and_import_seg_refresh() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);
    app.settle(8);

    let (seg_a_id, seg_b_id, lbl_b_id) = {
        let s = app.app.session_mut().unwrap();
        let a = s.annotations_mut().create_seg_channel("Seg A").unwrap();
        let _ = s.annotations_mut().allocate_label(Some("AOnly")).unwrap();
        let b = s.annotations_mut().create_seg_channel("Seg B").unwrap();
        let _ = s.annotations_mut().allocate_label(Some("BFirst")).unwrap();
        let lbl_b = s
            .annotations_mut()
            .allocate_label(Some("BOnly"))
            .unwrap()
            .label_id;
        assert!(lbl_b >= 2);
        let mut voxels = vec![0u16; 64 * 64 * 64];
        voxels[(4 * 64 + 4) * 64 + 4] = lbl_b;
        let mut edits = HashMap::new();
        edits.insert(
            LabelChunkKey {
                channel: b.id,
                t: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            voxels,
        );
        s.annotations_mut()
            .seg_mut()
            .unwrap()
            .apply_l0_edits("paint BOnly", edits)
            .unwrap();
        s.annotations_mut().select_seg_channel(a.id);
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            a.id,
        )));
        s.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
            SegToolKind::PaintBrush,
        )));
        (a.id, b.id, lbl_b)
    };
    app.step();

    app.click_exact_text("Clear all");
    app.step();
    assert!(app.find_exact_text("Clear all labels").is_some());

    assert!(
        app.app.enter_vr(shared_gpu()).is_err(),
        "enter_vr must be rejected while a blocking modal is open"
    );
    app.key_tap(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(
        app.app.session().unwrap().state().timepoint,
        0,
        "viewer shortcuts must be blocked behind a modal"
    );

    app.key_tap(Key::Escape, Modifiers::NONE);
    assert!(app.find_exact_text("Clear all labels").is_none());
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Seg(SegToolKind::PaintBrush),
        "Escape dismissing a modal must not double-consume into viewer tool reset"
    );

    app.click_exact_text("Clear all");
    app.step();
    assert!(app.find_exact_text("Clear all labels").is_some());
    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut().select_seg_channel(seg_b_id);
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            seg_b_id,
        )));
    }
    let confirm_btn = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Clear all")
        .unwrap()
        .1
        .center();
    app.click_pos(confirm_btn);
    app.step();

    let seg_a_labels = app
        .app
        .session()
        .unwrap()
        .annotations()
        .seg()
        .unwrap()
        .list_labels(seg_a_id)
        .unwrap();
    let seg_b_labels = app
        .app
        .session()
        .unwrap()
        .annotations()
        .seg()
        .unwrap()
        .list_labels(seg_b_id)
        .unwrap();
    assert!(
        seg_a_labels.is_empty(),
        "ConfirmAction must clear the bound Seg A channel"
    );
    assert!(
        seg_b_labels.iter().any(|l| l.label_id == lbl_b_id),
        "ConfirmAction must not clear the newly selected Seg B channel"
    );

    let tr_ch = app
        .app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .create_track_channel("Tr")
        .unwrap();
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(
            tr_ch.id,
        )));
    app.step();

    app.click_exact_text("Import from segmentation...");
    app.step();
    assert!(app.find_exact_text("Import from segmentation").is_some());
    assert!(app.find_text_containing("Seg A Tracks").is_some());

    let combo_pos = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Seg A")
        .unwrap()
        .1
        .center();
    app.click_pos(combo_pos);
    app.step();
    let seg_b_opt = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Seg B")
        .unwrap()
        .1
        .center();
    app.click_pos(seg_b_opt);
    app.step();
    assert!(
        app.find_text_containing("Seg B Tracks").is_some(),
        "switching ImportFromSegModal source must refresh target_name"
    );
    app.click_exact_text("Selected labels");
    app.step();
    let import_btn = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Import")
        .unwrap()
        .1
        .center();
    app.click_pos(import_btn);
    app.step();

    let imported_ch = app
        .app
        .session()
        .unwrap()
        .annotations()
        .track_channels()
        .into_iter()
        .find(|c| c.name == "Seg B Tracks")
        .expect("Import from segmentation must create Seg B Tracks channel");
    let imported_tracks = app
        .app
        .session()
        .unwrap()
        .annotations()
        .tracks()
        .unwrap()
        .list_tracks(imported_ch.id)
        .unwrap();
    assert!(
        imported_tracks.iter().any(|t| t.name == "BOnly"),
        "switching ImportFromSegModal source must refresh selected_labels to include label 2 (BOnly), got: {:?}",
        imported_tracks
    );

    app.click_exact_text("Help");
    app.step();
    app.click_exact_text("About");
    app.step();
    assert!(app.find_exact_text("About Mirante4D").is_some());
    app.app
        .request_open_in_new_tab(shared_gpu(), &fx.series_4d_4);
    app.step();
    app.step();
    assert!(
        app.find_text_containing("already open").is_some(),
        "duplicate_notice should appear, got: {}",
        app.all_text_joined()
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::FocusBox));
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::FocusBox
    );
    app.app.enter_vr(shared_gpu()).unwrap();
    assert!(app.app.is_vr_active());
    assert_ne!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::FocusBox,
        "enter_vr must exit focus_roi editing"
    );
    app.app.exit_vr();
    app.step();
    assert!(
        app.find_exact_text("About Mirante4D").is_none(),
        "enter_vr must clear open non-blocking modals"
    );
    assert!(
        app.find_text_containing("already open").is_none(),
        "enter_vr must clear duplicate_notice"
    );
}
