use m4d_annotations::{
    AnnotationError, AnnotationSessionDir, SegmentationStore, TracksStore,
    remove_orphan_sessions_for_package,
};
use m4d_format::LevelInfo;
use std::fs;
use tempfile::tempdir;
use uuid::Uuid;

#[test]
fn track_only_crashed_session_is_recovered_and_empty_sessions_cleaned() {
    let scratch = tempdir().unwrap();
    let pkg_id = Uuid::new_v4();

    let empty_dir_path = {
        let s = AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "Empty").unwrap();
        let _ = TracksStore::open(&s.tracks_db_path()).unwrap();
        s.dir().to_path_buf()
    };
    assert!(empty_dir_path.exists());

    let tracks_dir_path = {
        let s =
            AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "TrackOnly").unwrap();
        let mut tracks = TracksStore::open(&s.tracks_db_path()).unwrap();
        let ch = tracks.create_channel("Lineage").unwrap();
        let tr = tracks.create_track(ch.id, Some("CellA"), None).unwrap();
        tracks.set_point(tr.id, 0, [1.5, 2.5, 3.5]).unwrap();
        s.dir().to_path_buf()
    };

    let found = AnnotationSessionDir::find_recoverable(Some(scratch.path()), pkg_id);
    assert!(!empty_dir_path.exists());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].dir, tracks_dir_path);
    assert!(!found[0].has_segmentation);
    assert!(found[0].has_tracks);

    let mut recovered = AnnotationSessionDir::recover(&found[0]).unwrap();
    let tracks = TracksStore::open(&recovered.tracks_db_path()).unwrap();
    let channels = tracks.list_channels().unwrap();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].name, "Lineage");
    assert_eq!(tracks.points_for_channel(channels[0].id).unwrap().len(), 1);
    drop(tracks);

    recovered.mark_clean_close();
    drop(recovered);
    assert!(!tracks_dir_path.exists());
}

#[test]
fn session_lock_prevents_concurrent_discard_zombie_resurrection_and_corrupt_deletion() {
    let scratch = tempdir().unwrap();
    let pkg_id = Uuid::new_v4();

    let live = AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "Live").unwrap();
    {
        let mut tracks = TracksStore::open(&live.tracks_db_path()).unwrap();
        tracks.create_channel("Active").unwrap();
    }
    assert!(AnnotationSessionDir::find_recoverable(Some(scratch.path()), pkg_id).is_empty());

    let crashed_dir = {
        let s = AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "Crashed").unwrap();
        let mut seg = SegmentationStore::open(
            &s.segmentation_db_path(),
            [64, 64, 64],
            vec![LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [1, 1, 1],
            }],
        )
        .unwrap();
        seg.create_channel("Cells").unwrap();
        s.dir().to_path_buf()
    };

    let found = AnnotationSessionDir::find_recoverable(Some(scratch.path()), pkg_id);
    assert_eq!(found.len(), 1);
    let rec = found[0].clone();

    let held = AnnotationSessionDir::recover(&rec).unwrap();
    assert!(matches!(
        AnnotationSessionDir::recover(&rec),
        Err(AnnotationError::SessionLocked)
    ));
    assert!(matches!(
        AnnotationSessionDir::discard(&rec),
        Err(AnnotationError::SessionLocked)
    ));
    assert!(AnnotationSessionDir::find_recoverable(Some(scratch.path()), pkg_id).is_empty());
    assert!(crashed_dir.exists());
    drop(held);

    AnnotationSessionDir::discard(&rec).unwrap();
    assert!(!crashed_dir.exists());
    assert!(AnnotationSessionDir::recover(&rec).is_err());
    assert!(!crashed_dir.exists());
    assert!(AnnotationSessionDir::discard(&rec).is_ok());

    let corrupt_dir = {
        let s = AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "Corrupt").unwrap();
        fs::write(s.segmentation_db_path(), b"not a valid sqlite database").unwrap();
        s.dir().to_path_buf()
    };
    let found_after_corrupt = AnnotationSessionDir::find_recoverable(Some(scratch.path()), pkg_id);
    assert!(found_after_corrupt.is_empty());
    assert!(corrupt_dir.exists());

    let readonly_only_dir = {
        let s = AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "ReadOnly").unwrap();
        let mut seg = SegmentationStore::open(
            &s.segmentation_db_path(),
            [64, 64, 64],
            vec![LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [1, 1, 1],
            }],
        )
        .unwrap();
        seg.create_channel_with_mode("Packaged", true).unwrap();
        s.dir().to_path_buf()
    };
    assert!(AnnotationSessionDir::find_recoverable(Some(scratch.path()), pkg_id).is_empty());
    assert!(!readonly_only_dir.exists());

    let wal_pkg_id = Uuid::new_v4();
    let wal_live =
        AnnotationSessionDir::create_new(Some(scratch.path()), wal_pkg_id, "WalLive").unwrap();
    let mut wal_tracks = TracksStore::open(&wal_live.tracks_db_path()).unwrap();
    let ch = wal_tracks.create_channel("WalChannel").unwrap();
    let tr = wal_tracks
        .create_track(ch.id, Some("WalCell"), None)
        .unwrap();
    wal_tracks.set_point(tr.id, 0, [9.0, 8.0, 7.0]).unwrap();
    let wal_crash_dir = {
        let s =
            AnnotationSessionDir::create_new(Some(scratch.path()), wal_pkg_id, "WalCrash").unwrap();
        fs::copy(wal_live.tracks_db_path(), s.tracks_db_path()).unwrap();
        let src_wal = wal_live.dir().join("tracks.sqlite-wal");
        assert!(src_wal.exists());
        fs::copy(&src_wal, s.dir().join("tracks.sqlite-wal")).unwrap();
        s.dir().to_path_buf()
    };
    let wal_found = AnnotationSessionDir::find_recoverable(Some(scratch.path()), wal_pkg_id);
    assert_eq!(wal_found.len(), 1);
    assert_eq!(wal_found[0].dir, wal_crash_dir);
    assert!(wal_found[0].has_tracks);
    let mut wal_rec = AnnotationSessionDir::recover(&wal_found[0]).unwrap();
    let wal_restored = TracksStore::open(&wal_rec.tracks_db_path()).unwrap();
    assert_eq!(wal_restored.list_channels().unwrap().len(), 1);
    drop(wal_restored);
    wal_rec.mark_clean_close();
    drop(wal_rec);
    drop(wal_tracks);
    drop(wal_live);

    drop(live);
}

#[test]
fn remove_orphan_sessions_cleans_dead_and_preserves_live_locked() {
    let scratch = tempdir().unwrap();
    let pkg_id = Uuid::new_v4();

    let live = AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "Live").unwrap();
    let dead_dir = {
        let s = AnnotationSessionDir::create_new(Some(scratch.path()), pkg_id, "Dead").unwrap();
        let mut tracks = TracksStore::open(&s.tracks_db_path()).unwrap();
        tracks.create_channel("Orphan").unwrap();
        s.dir().to_path_buf()
    };
    assert!(dead_dir.exists());

    remove_orphan_sessions_for_package(Some(scratch.path()), pkg_id);
    assert!(!dead_dir.exists());
    assert!(live.dir().exists());

    let live_dir = live.dir().to_path_buf();
    let pkg_parent = live_dir.parent().unwrap().to_path_buf();
    drop(live);
    remove_orphan_sessions_for_package(Some(scratch.path()), pkg_id);
    assert!(!live_dir.exists());
    assert!(!pkg_parent.exists());
}
