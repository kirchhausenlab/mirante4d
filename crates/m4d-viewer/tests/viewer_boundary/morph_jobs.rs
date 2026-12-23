use m4d_annotations::MorphOp;
use m4d_testkit::packages::build_4d_2lod_multibrick_pkg;
use m4d_viewer::{ChannelSelection, MemoryBudgets, SegJobStatus, ViewerCommand, ViewerSession};
use std::time::{Duration, Instant};
use tempfile::tempdir;

#[test]
fn async_expand_shrink_and_morphology_commit_undo_and_cancel() {
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();

    let ch = session
        .annotations_mut()
        .create_seg_channel("AsyncMorph")
        .unwrap();
    session.annotations_mut().select_seg_channel(ch.id);
    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
        ch.id,
    )));
    session.annotations_mut().brush_3d = true;
    session.annotations_mut().brush_radius = 4.0;
    assert!(
        session
            .annotations_mut()
            .paint_at(0, [32.5, 32.5, 16.5], false, None)
            .unwrap()
    );
    assert_eq!(
        session
            .annotations_mut()
            .pick_label_at(0, [38, 32, 16])
            .unwrap(),
        0
    );

    session.annotations_mut().expand_shrink_voxels = 3;
    assert!(session.annotations_mut().start_expand_shrink(0).unwrap());
    assert!(session.annotations().is_seg_job_running());
    assert!(matches!(
        session.annotations().pending_seg_job_status(),
        Some(SegJobStatus::Morph {
            label: "Expanding",
            ..
        })
    ));
    let deadline = Instant::now() + Duration::from_secs(10);
    while session.annotations().is_seg_job_running() && Instant::now() < deadline {
        let _ = session.annotations_mut().poll_pending_seg_job();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!session.annotations().is_seg_job_running());
    assert_eq!(
        session
            .annotations_mut()
            .pick_label_at(0, [38, 32, 16])
            .unwrap(),
        1
    );

    assert!(session.annotations_mut().undo_seg().unwrap());
    assert_eq!(
        session
            .annotations_mut()
            .pick_label_at(0, [38, 32, 16])
            .unwrap(),
        0
    );

    session.annotations_mut().morph_radius = 2.0;
    session.annotations_mut().morph_physical = false;
    assert!(
        session
            .annotations_mut()
            .start_morphology(0, MorphOp::Dilate)
            .unwrap()
    );
    session.annotations_mut().cancel_pending_seg_job();
    assert!(!session.annotations().is_seg_job_running());
    assert_eq!(
        session
            .annotations_mut()
            .pick_label_at(0, [38, 32, 16])
            .unwrap(),
        0
    );
}
