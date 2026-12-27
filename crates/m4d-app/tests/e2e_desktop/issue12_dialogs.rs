use crate::common::{E2eApp, shared_fixtures, shared_gpu};
use crossbeam_channel::Sender;
use m4d_annotations::LabelChunkKey;
use m4d_app::{DialogMapFn, DialogProvider, DialogResult};
use m4d_testkit::sources::write_synthetic_ome_tiff;
use m4d_viewer::{ChannelSelection, FillSeedRequest, ViewerCommand};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::tempdir;

enum PendingDialogKind {
    Single(DialogMapFn),
    ImportFiles(u64),
}

struct PendingDialog {
    kind: &'static str,
    tx: Sender<DialogResult>,
    handler: PendingDialogKind,
}

#[derive(Clone, Default)]
struct DeferredDialogProvider {
    pending: Arc<Mutex<VecDeque<PendingDialog>>>,
}

impl DeferredDialogProvider {
    fn new() -> Self {
        Self::default()
    }

    fn resolve_next(&self, expected_kind: &str, path: Option<PathBuf>) {
        let item = self
            .pending
            .lock()
            .unwrap()
            .pop_front()
            .expect("expected pending dialog");
        assert_eq!(item.kind, expected_kind);
        let PendingDialogKind::Single(map) = item.handler else {
            panic!("expected single-path dialog for {expected_kind}");
        };
        let _ = item.tx.send(map(path));
    }

    fn resolve_next_files(&self, expected_kind: &str, paths: Option<Vec<PathBuf>>) {
        let item = self
            .pending
            .lock()
            .unwrap()
            .pop_front()
            .expect("expected pending dialog");
        assert_eq!(item.kind, expected_kind);
        let PendingDialogKind::ImportFiles(row_id) = item.handler else {
            panic!("expected multi-file dialog for {expected_kind}");
        };
        let _ = item
            .tx
            .send(DialogResult::PickImportFiles { row_id, paths });
    }

    fn pending_len(&self) -> usize {
        self.pending.lock().unwrap().len()
    }
}

impl DialogProvider for DeferredDialogProvider {
    fn open_package(&self, _start_dir: Option<&Path>, tx: Sender<DialogResult>) {
        self.pending.lock().unwrap().push_back(PendingDialog {
            kind: "open_package",
            tx,
            handler: PendingDialogKind::Single(Box::new(DialogResult::OpenPackage)),
        });
    }

    fn save_screenshot(
        &self,
        _start_dir: Option<&Path>,
        _default_name: &str,
        tx: Sender<DialogResult>,
    ) {
        self.pending.lock().unwrap().push_back(PendingDialog {
            kind: "save_screenshot",
            tx,
            handler: PendingDialogKind::Single(Box::new(DialogResult::SaveScreenshot)),
        });
    }

    fn pick_import_source(&self, row_id: u64, _start_dir: Option<&Path>, tx: Sender<DialogResult>) {
        self.pending.lock().unwrap().push_back(PendingDialog {
            kind: "pick_import_source",
            tx,
            handler: PendingDialogKind::Single(Box::new(move |path| {
                DialogResult::PickImportSource { row_id, path }
            })),
        });
    }

    fn pick_import_files(&self, row_id: u64, _start_dir: Option<&Path>, tx: Sender<DialogResult>) {
        self.pending.lock().unwrap().push_back(PendingDialog {
            kind: "pick_import_files",
            tx,
            handler: PendingDialogKind::ImportFiles(row_id),
        });
    }

    fn pick_folder_as(
        &self,
        _title: &str,
        _start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    ) {
        self.pending.lock().unwrap().push_back(PendingDialog {
            kind: "pick_folder",
            tx,
            handler: PendingDialogKind::Single(map),
        });
    }

    fn save_file_as(
        &self,
        _title: &str,
        _exts: &[&str],
        _start_dir: Option<&Path>,
        _default_name: &str,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    ) {
        self.pending.lock().unwrap().push_back(PendingDialog {
            kind: "save_file",
            tx,
            handler: PendingDialogKind::Single(map),
        });
    }

    fn open_file_as(
        &self,
        _title: &str,
        _exts: &[&str],
        _start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    ) {
        self.pending.lock().unwrap().push_back(PendingDialog {
            kind: "open_file",
            tx,
            handler: PendingDialogKind::Single(map),
        });
    }
}

#[test]
fn async_dialogs_bind_channels_survive_row_delete_and_stale_fill_confirm_prunes() {
    let fx = shared_fixtures();
    let dir = tempdir().unwrap();
    let tiff_path = dir.path().join("row2.ome.tif");
    write_synthetic_ome_tiff(&tiff_path, 16, 16, 8, 1, 1);

    let deferred = DeferredDialogProvider::new();
    let mut app = E2eApp::with_custom_dialogs(1280, 1100, Arc::new(deferred.clone()));
    app.step();

    app.click_exact_text("Set up a new dataset");
    app.step();
    app.click_exact_text("Add new channel");
    app.step();

    let mut file_btns: Vec<_> = app
        .last_texts
        .iter()
        .filter(|(t, _)| t == "Files...")
        .map(|(_, r)| r.center())
        .collect();
    file_btns.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(file_btns.len(), 2);
    app.click_pos(file_btns[1]);
    app.step();
    assert_eq!(deferred.pending_len(), 1);

    let mut remove_btns: Vec<_> = app
        .last_accessible
        .iter()
        .filter(|(t, _)| t == "Remove channel")
        .map(|(_, r)| r.center())
        .collect();
    remove_btns.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(remove_btns.len(), 2);
    app.click_pos(remove_btns[0]);
    app.step();

    deferred.resolve_next_files("pick_import_files", Some(vec![tiff_path]));
    app.step();
    assert!(
        app.find_text_containing("row2.ome.tif").is_some(),
        "PickImportFiles must resolve by stable row_id after earlier row deletion, got: {}",
        app.all_text_joined()
    );

    app.open_package(&fx.series_4d_4);
    app.settle(8);

    let (seg_a_id, seg_b_id, tr_a_id, tr_b_id) = {
        let s = app.app.session_mut().unwrap();
        let seg_a = s.annotations_mut().create_seg_channel("Seg A").unwrap();
        let lbl_a = s
            .annotations_mut()
            .allocate_label(Some("LblA"))
            .unwrap()
            .label_id;
        let mut voxels = vec![0u16; 64 * 64 * 64];
        voxels[(2 * 64 + 2) * 64 + 2] = lbl_a;
        let mut edits = HashMap::new();
        edits.insert(
            LabelChunkKey {
                channel: seg_a.id,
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
            .apply_l0_edits("paint A", edits)
            .unwrap();
        let seg_b = s.annotations_mut().create_seg_channel("Seg B").unwrap();

        let tr_a = s
            .annotations_mut()
            .create_track_channel("TrackChA")
            .unwrap();
        let rec_a = s
            .annotations_mut()
            .tracks_mut()
            .unwrap()
            .create_track(tr_a.id, Some("TrackA"), None)
            .unwrap();
        s.annotations_mut()
            .tracks_mut()
            .unwrap()
            .set_point(rec_a.id, 0, [1.0, 2.0, 3.0])
            .unwrap();

        let tr_b = s
            .annotations_mut()
            .create_track_channel("TrackChB")
            .unwrap();
        let rec_b = s
            .annotations_mut()
            .tracks_mut()
            .unwrap()
            .create_track(tr_b.id, Some("TrackB"), None)
            .unwrap();
        s.annotations_mut()
            .tracks_mut()
            .unwrap()
            .set_point(rec_b.id, 0, [4.0, 5.0, 6.0])
            .unwrap();

        s.annotations_mut().select_track_channel(tr_a.id);
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(
            tr_a.id,
        )));
        (seg_a.id, seg_b.id, tr_a.id, tr_b.id)
    };
    app.step();

    app.click_exact_text("File");
    let tracks_menu = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Tracks")
        .unwrap()
        .1
        .center();
    app.move_pointer(tracks_menu);
    app.step();
    app.click_exact_text("Export CSV...");
    app.step();
    assert_eq!(deferred.pending_len(), 1);

    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut().select_track_channel(tr_b_id);
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(
            tr_b_id,
        )));
    }
    app.step();

    let csv_out = dir.path().join("bound_tracks.csv");
    deferred.resolve_next("save_file", Some(csv_out.clone()));
    app.step();
    let csv_txt = std::fs::read_to_string(&csv_out).expect("tracks csv must be written");
    assert!(
        csv_txt.contains("TrackA") && !csv_txt.contains("TrackB"),
        "ExportTracksCsv must bind channel_id {tr_a_id} at launch, got:\n{csv_txt}"
    );

    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut().select_seg_channel(seg_a_id);
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            seg_a_id,
        )));
    }
    app.step();

    app.click_exact_text("File");
    let seg_menu = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Segmentation")
        .unwrap()
        .1
        .center();
    app.move_pointer(seg_menu);
    app.step();
    app.click_exact_text("Export TIFF...");
    app.step();
    assert!(
        app.find_text_containing("Export segmentation TIFF")
            .is_some()
    );
    app.click_exact_text("Export...");
    app.step();
    assert_eq!(deferred.pending_len(), 1);

    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut().select_seg_channel(seg_b_id);
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            seg_b_id,
        )));
    }
    app.step();
    app.click_exact_text("File");
    let seg_menu = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Segmentation")
        .unwrap()
        .1
        .center();
    app.move_pointer(seg_menu);
    app.step();
    app.click_exact_text("Export TIFF...");
    app.step();
    app.click_exact_text("All T");
    app.step();
    app.click_exact_text("Export...");
    app.step();
    assert_eq!(deferred.pending_len(), 2);

    let tif_out = dir.path().join("bound_seg_a.tif");
    deferred.resolve_next("save_file", Some(tif_out.clone()));
    deferred.resolve_next("pick_folder", None);
    app.step();
    assert!(
        tif_out.exists(),
        "overlapping single-frame TIFF export must survive canceling range export"
    );
    let mut dec = tiff::decoder::Decoder::new(std::fs::File::open(&tif_out).unwrap()).unwrap();
    let mut any_nonzero = false;
    loop {
        if let tiff::decoder::DecodingResult::U16(buf) = dec.read_image().unwrap()
            && buf.iter().any(|&v| v != 0)
        {
            any_nonzero = true;
        }
        if !dec.more_images() {
            break;
        }
        dec.next_image().unwrap();
    }
    assert!(
        any_nonzero,
        "ExportSegTiff must export bound Seg A channel ({seg_a_id}) rather than switched empty Seg B"
    );

    app.click_exact_text("File");
    let tracks_menu = app
        .last_texts
        .iter()
        .rfind(|(t, _)| t == "Tracks")
        .unwrap()
        .1
        .center();
    app.move_pointer(tracks_menu);
    app.step();
    app.click_exact_text("Export CSV...");
    app.step();
    assert_eq!(deferred.pending_len(), 1);
    app.app.enter_vr(shared_gpu()).unwrap();
    let vr_csv = dir.path().join("vr_dropped.csv");
    deferred.resolve_next("save_file", Some(vr_csv.clone()));
    app.step();
    assert!(
        !vr_csv.exists(),
        "enter_vr must reset dialog channel and skip poll_dialogs while VR is active"
    );
    app.app.exit_vr();
    app.step();

    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut().select_seg_channel(seg_a_id);
        s.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
            seg_a_id,
        )));
        let reader = s.reader().clone();
        let started = s.annotations_mut().start_fill_at(
            reader,
            &FillSeedRequest {
                source_channel: 0,
                t: 0,
                voxel: [2, 2, 2],
                iso_range: None,
                seed_ray_voxel: None,
                displayed_scale: 1.0,
            },
        );
        assert!(started, "connected fill must start");
    }
    app.app.request_close_tab(shared_gpu(), 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut saw_pruned_repaint = false;
    while Instant::now() < deadline {
        app.step();
        let fill_done = !app
            .app
            .session()
            .unwrap()
            .annotations()
            .is_seg_job_running();
        if fill_done {
            saw_pruned_repaint = app.app.needs_repaint();
            if app.find_exact_text("Cancel Connected Fill").is_some() {
                assert!(
                    saw_pruned_repaint,
                    "finishing fill mid-frame must schedule a repaint to prune the stale modal"
                );
                app.step();
            }
            assert!(
                app.find_exact_text("Cancel Connected Fill").is_none(),
                "stale CancelFill modal must be pruned when fill completes"
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        saw_pruned_repaint,
        "completing a background fill must request a repaint so UI never stalls in ControlFlow::Wait"
    );
}
