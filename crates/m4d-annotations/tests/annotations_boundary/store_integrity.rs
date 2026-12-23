use m4d_annotations::{
    LABEL_CHUNK_VOXELS, LabelChunkKey, LabelInfo, SegmentationStore, TracksStore,
    convert_segmentation_to_tracks, export_tracks_csv, import_tracks_csv,
};
use m4d_format::LevelInfo;
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::fs;
use tempfile::tempdir;

pub(crate) fn two_level_pyramid(dims: [u32; 3]) -> Vec<LevelInfo> {
    vec![
        LevelInfo {
            dimensions_xyz: dims,
            scale_xyz: [1, 1, 1],
        },
        LevelInfo {
            dimensions_xyz: [dims[0].div_ceil(2), dims[1].div_ceil(2), dims[2]],
            scale_xyz: [2, 2, 1],
        },
    ]
}

#[test]
fn lru_cache_evicts_cleanly_past_256_chunks_and_preserves_peek_cached_voxel() {
    let dir = tempdir().unwrap();
    let dims = [64 * 20, 64 * 20, 64];
    let mut seg = SegmentationStore::open(
        &dir.path().join("lru.sqlite"),
        dims,
        two_level_pyramid(dims),
    )
    .unwrap();
    let ch = seg.create_channel("Grid").unwrap();

    let total_chunks = 262u32;
    let mut edits = HashMap::new();
    for idx in 0..total_chunks {
        let bx = idx % 20;
        let by = idx / 20;
        let key = LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx,
            by,
            bz: 0,
        };
        let mut voxels = vec![0u16; LABEL_CHUNK_VOXELS];
        voxels[0] = (idx + 1) as u16;
        edits.insert(key, voxels);
    }
    seg.apply_l0_edits("Populate", edits).unwrap();

    for pass in 0..2 {
        for idx in 0..256u32 {
            let key = LabelChunkKey {
                channel: ch.id,
                t: 0,
                lod: 0,
                bx: idx % 20,
                by: idx / 20,
                bz: 0,
            };
            let chunk = seg.read_chunk(key).unwrap();
            assert_eq!(chunk[0], (idx + 1) as u16, "pass {pass} chunk {idx}");
        }
    }

    for idx in 256..total_chunks {
        let bx = idx % 20;
        let by = idx / 20;
        let key = LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx,
            by,
            bz: 0,
        };
        let chunk = seg.read_chunk(key).unwrap();
        assert_eq!(chunk[0], (idx + 1) as u16);
        assert_eq!(
            seg.peek_cached_voxel(ch.id, 0, [bx * 64, by * 64, 0]),
            (idx + 1) as u16
        );
    }

    assert_eq!(seg.peek_cached_voxel(ch.id, 0, [0, 0, 0]), 0);
    assert_eq!(seg.pick_label_at(ch.id, 0, [0, 0, 0]).unwrap(), 1);
}

#[test]
fn tracks_import_sqlite_csv_and_seg_preserve_lineage_dedup_points_and_keep_undo_intact() {
    let dir = tempdir().unwrap();

    let src_db = dir.path().join("src_tracks.sqlite");
    {
        let mut src = TracksStore::open(&src_db).unwrap();
        let ch = src.create_channel("LineageSrc").unwrap();
        let child_first = src.create_track(ch.id, Some("Daughter"), None).unwrap();
        let parent_second = src.create_track(ch.id, Some("Mother"), None).unwrap();
        let mut updated_child = child_first.clone();
        updated_child.parent_id = Some(parent_second.id);
        updated_child.visible = false;
        updated_child.locked = true;
        updated_child.color_override = None;
        src.update_track_metadata(&updated_child).unwrap();
        src.set_point(parent_second.id, 0, [1.0, 2.0, 3.0]).unwrap();
        let mut unlock_child = updated_child.clone();
        unlock_child.locked = false;
        src.update_track_metadata(&unlock_child).unwrap();
        src.set_point(child_first.id, 1, [4.0, 5.0, 6.0]).unwrap();
        src.update_track_metadata(&updated_child).unwrap();
    }

    let mut dst = TracksStore::open(&dir.path().join("dst_tracks.sqlite")).unwrap();
    let user_ch = dst.create_channel("UserWork").unwrap();
    let user_tr = dst.create_track(user_ch.id, Some("Manual"), None).unwrap();
    dst.set_point(user_tr.id, 0, [10.0, 20.0, 30.0]).unwrap();
    dst.set_point(user_tr.id, 1, [11.0, 21.0, 31.0]).unwrap();
    assert!(dst.undo().unwrap());
    assert!(dst.can_undo());
    assert!(dst.can_redo());

    let imported = dst.import_sqlite(&src_db).unwrap();
    assert_eq!(imported.len(), 1);
    assert!(!dst.is_channel_dirty(imported[0].id));
    assert!(dst.can_undo());
    assert!(dst.can_redo());

    let imp_tracks = dst.list_tracks(imported[0].id).unwrap();
    assert_eq!(imp_tracks.len(), 2);
    let mother = imp_tracks.iter().find(|t| t.name == "Mother").unwrap();
    let daughter = imp_tracks.iter().find(|t| t.name == "Daughter").unwrap();
    assert_eq!(daughter.parent_id, Some(mother.id));
    assert!(!daughter.visible);
    assert!(daughter.locked);
    assert_eq!(daughter.color_override, None);
    assert_eq!(dst.points_for_channel(imported[0].id).unwrap().len(), 2);

    assert!(dst.redo().unwrap());
    assert_eq!(dst.points_for_track(user_tr.id).unwrap().len(), 2);
    assert!(dst.undo().unwrap());
    assert_eq!(dst.points_for_channel(imported[0].id).unwrap().len(), 2);

    let exported_csv = dir.path().join("roundtrip_lineage.csv");
    assert_eq!(
        export_tracks_csv(&dst, imported[0].id, &exported_csv).unwrap(),
        2
    );
    let (rt_ch, rt_count) = import_tracks_csv(&mut dst, &exported_csv, "RoundTrip").unwrap();
    assert_eq!(rt_count, 2);
    let rt_tracks = dst.list_tracks(rt_ch.id).unwrap();
    let rt_mother = rt_tracks.iter().find(|t| t.name == "Mother").unwrap();
    let rt_daughter = rt_tracks.iter().find(|t| t.name == "Daughter").unwrap();
    assert_eq!(rt_daughter.parent_id, Some(rt_mother.id));

    let dup_csv = dir.path().join("forward_and_dup.csv");
    fs::write(
        &dup_csv,
        "track_id,t,x,y,z,parent_id,name\n\
         child_ext,0,1.0,2.0,3.0,parent_ext,Child\n\
         child_ext,0,9.0,8.0,7.0,parent_ext,Child\n\
         parent_ext,0,5.0,5.0,5.0,,Parent\n",
    )
    .unwrap();
    let (dup_ch, dup_count) = import_tracks_csv(&mut dst, &dup_csv, "ForwardDup").unwrap();
    let dup_pts = dst.points_for_channel(dup_ch.id).unwrap();
    assert_eq!(dup_count, 2);
    assert_eq!(dup_pts.len(), 2);
    let dup_tracks = dst.list_tracks(dup_ch.id).unwrap();
    let p_tr = dup_tracks.iter().find(|t| t.name == "Parent").unwrap();
    let c_tr = dup_tracks.iter().find(|t| t.name == "Child").unwrap();
    assert_eq!(c_tr.parent_id, Some(p_tr.id));
    let c_pt = dst.points_for_track(c_tr.id).unwrap();
    assert_eq!((c_pt[0].x, c_pt[0].y, c_pt[0].z), (9.0, 8.0, 7.0));

    let cyclic_csv = dir.path().join("cyclic.csv");
    fs::write(
        &cyclic_csv,
        "track_id,t,x,y,z,parent_id\n\
         a,0,1,1,1,b\n\
         b,0,2,2,2,a\n",
    )
    .unwrap();
    let channels_before = dst.list_channels().unwrap().len();
    assert!(import_tracks_csv(&mut dst, &cyclic_csv, "Cycle").is_err());
    assert_eq!(dst.list_channels().unwrap().len(), channels_before);

    let mut seg = SegmentationStore::open(
        &dir.path().join("seg_conv.sqlite"),
        [64, 64, 64],
        two_level_pyramid([64, 64, 64]),
    )
    .unwrap();
    let seg_ch = seg.create_channel("Cells").unwrap();
    let lbl = seg.allocate_label(seg_ch.id, Some("Nucleus")).unwrap();
    let mut chunk = vec![0u16; LABEL_CHUNK_VOXELS];
    chunk[(10 * 64 + 10) * 64 + 10] = lbl.label_id;
    let mut edits = HashMap::new();
    edits.insert(
        LabelChunkKey {
            channel: seg_ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        chunk,
    );
    seg.apply_l0_edits("Paint", edits).unwrap();

    assert!(dst.can_undo());
    assert!(dst.can_redo());
    let conv = convert_segmentation_to_tracks(
        &mut seg,
        &mut dst,
        seg_ch.id,
        1,
        [1.0, 1.0, 1.0],
        "Converted",
        None,
    )
    .unwrap();
    assert_eq!((conv.track_count, conv.point_count), (1, 1));
    assert!(dst.can_undo());
    assert!(dst.can_redo());
}

#[test]
fn delete_and_clear_purge_undo_avoid_id_reuse_and_enforce_track_integrity() {
    let dir = tempdir().unwrap();

    let mut seg = SegmentationStore::open(
        &dir.path().join("seg_purge.sqlite"),
        [64, 64, 64],
        two_level_pyramid([64, 64, 64]),
    )
    .unwrap();
    let ch0 = seg.create_channel("Ch0").unwrap();
    let ch1 = seg.create_channel("Ch1").unwrap();
    let l0 = seg.allocate_label(ch0.id, Some("A")).unwrap();
    let l1 = seg.allocate_label(ch1.id, Some("B")).unwrap();

    let mut c0 = vec![0u16; LABEL_CHUNK_VOXELS];
    c0[(5 * 64 + 5) * 64 + 5] = l0.label_id;
    let mut e0 = HashMap::new();
    e0.insert(
        LabelChunkKey {
            channel: ch0.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        c0,
    );
    seg.apply_l0_edits("Paint Ch0", e0).unwrap();

    let mut c1 = vec![0u16; LABEL_CHUNK_VOXELS];
    c1[(6 * 64 + 6) * 64 + 6] = l1.label_id;
    let mut e1 = HashMap::new();
    e1.insert(
        LabelChunkKey {
            channel: ch1.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        c1,
    );
    seg.apply_l0_edits("Paint Ch1", e1).unwrap();

    seg.delete_channel(ch0.id).unwrap();
    let ch2 = seg.create_channel("Ch2").unwrap();
    assert!(ch2.id > ch1.id);

    seg.undo().unwrap();
    assert_eq!(seg.pick_label_at(ch1.id, 0, [6, 6, 6]).unwrap(), 0);
    assert!(!seg.undo_history().can_undo());
    seg.redo().unwrap();
    assert_eq!(
        seg.pick_label_at(ch1.id, 0, [6, 6, 6]).unwrap(),
        l1.label_id
    );

    seg.clear_all_labels(ch1.id).unwrap();
    assert!(!seg.undo_history().can_undo());
    assert!(!seg.undo_history().can_redo());

    let l2 = seg.allocate_label(ch2.id, Some("C")).unwrap();
    let mut c2 = vec![0u16; LABEL_CHUNK_VOXELS];
    c2[(4 * 64 + 4) * 64 + 4] = l2.label_id;
    let mut e2 = HashMap::new();
    e2.insert(
        LabelChunkKey {
            channel: ch2.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        c2,
    );
    seg.apply_l0_edits("Paint Ch2", e2).unwrap();
    seg.delete_label(ch2.id, l2.label_id, 1).unwrap();
    assert_eq!(seg.pick_label_at(ch2.id, 0, [4, 4, 4]).unwrap(), 0);
    assert!(!seg.undo_history().can_undo());
    assert!(!seg.undo_history().can_redo());
    assert!(seg.list_labels(ch2.id).unwrap().is_empty());
    let l2_next = seg.allocate_label(ch2.id, Some("C2")).unwrap();
    assert!(l2_next.label_id > l2.label_id);

    let mut tracks = TracksStore::open(&dir.path().join("tr_integrity.sqlite")).unwrap();
    let tch0 = tracks.create_channel("T0").unwrap();
    let tch1 = tracks.create_channel("T1").unwrap();
    let parent = tracks.create_track(tch0.id, Some("P"), None).unwrap();
    let child = tracks
        .create_track(tch0.id, Some("C"), Some(parent.id))
        .unwrap();
    let grandchild = tracks
        .create_track(tch0.id, Some("G"), Some(child.id))
        .unwrap();
    let other_ch_tr = tracks.create_track(tch1.id, Some("Other"), None).unwrap();

    let mut bad_self = parent.clone();
    bad_self.parent_id = Some(parent.id);
    assert!(tracks.update_track_metadata(&bad_self).is_err());

    let mut bad_cycle = parent.clone();
    bad_cycle.parent_id = Some(grandchild.id);
    assert!(tracks.update_track_metadata(&bad_cycle).is_err());

    let mut bad_cross = child.clone();
    bad_cross.parent_id = Some(other_ch_tr.id);
    assert!(tracks.update_track_metadata(&bad_cross).is_err());

    let mut bad_move = child.clone();
    bad_move.channel_id = tch1.id;
    assert!(tracks.update_track_metadata(&bad_move).is_err());

    assert!(tracks.set_point(999_999, 0, [1.0, 2.0, 3.0]).is_err());
    tracks.mark_all_clean();
    tracks.delete_point(parent.id, 42).unwrap();
    assert!(!tracks.is_channel_dirty(tch0.id));

    tracks.set_point(parent.id, 0, [1.0, 2.0, 3.0]).unwrap();
    tracks.delete_track(parent.id).unwrap();
    assert_eq!(tracks.get_track(child.id).unwrap().unwrap().parent_id, None);
    assert!(tracks.undo().unwrap());
    assert_eq!(
        tracks.get_track(child.id).unwrap().unwrap().parent_id,
        Some(parent.id)
    );
    assert_eq!(tracks.points_for_track(parent.id).unwrap().len(), 1);
    assert!(tracks.redo().unwrap());
    assert_eq!(tracks.get_track(child.id).unwrap().unwrap().parent_id, None);

    tracks.delete_channel(tch0.id).unwrap();
    let tch2 = tracks.create_channel("T2").unwrap();
    assert!(tch2.id > tch1.id);
    let fresh_tr = tracks.create_track(tch2.id, Some("Fresh"), None).unwrap();
    assert!(fresh_tr.id > other_ch_tr.id);

    tracks.clear_all_tracks(tch2.id).unwrap();
    assert!(tracks.list_tracks(tch2.id).unwrap().is_empty());
    assert!(tracks.undo().unwrap());
    assert!(tracks.list_tracks(tch1.id).unwrap().is_empty());
    assert!(!tracks.can_undo());
}

#[test]
fn single_transaction_atomicity_undo_rollback_and_import_validation() {
    let dir = tempdir().unwrap();
    let seg_path = dir.path().join("atomic_seg.sqlite");
    let mut seg =
        SegmentationStore::open(&seg_path, [64, 64, 64], two_level_pyramid([64, 64, 64])).unwrap();
    let ch = seg.create_channel("Atomic").unwrap();
    let lbl = seg.allocate_label(ch.id, Some("L1")).unwrap();
    seg.mark_all_clean();

    let key = LabelChunkKey {
        channel: ch.id,
        t: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let mut vox = vec![0u16; LABEL_CHUNK_VOXELS];
    vox[(8 * 64 + 8) * 64 + 8] = lbl.label_id;

    let ctrl = Connection::open(&seg_path).unwrap();
    ctrl.execute_batch(
        "CREATE TRIGGER fail_lod1 BEFORE INSERT ON chunks WHEN NEW.lod = 1
         BEGIN SELECT RAISE(ABORT, 'simulated disk full at lod1'); END;",
    )
    .unwrap();

    let mut edits = HashMap::new();
    edits.insert(key, vox.clone());
    assert!(seg.apply_l0_edits("ShouldRollBack", edits).is_err());

    ctrl.execute_batch("DROP TRIGGER fail_lod1;").unwrap();
    assert_eq!(seg.pick_label_at(ch.id, 0, [8, 8, 8]).unwrap(), 0);
    assert_eq!(seg.peek_cached_voxel(ch.id, 0, [8, 8, 8]), 0);
    assert!(!seg.undo_history().can_undo());
    assert!(!seg.is_channel_dirty(ch.id));

    let mut edits_ok = HashMap::new();
    edits_ok.insert(key, vox);
    seg.apply_l0_edits("Commit", edits_ok).unwrap();
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [8, 8, 8]).unwrap(),
        lbl.label_id
    );
    assert!(seg.undo_history().can_undo());

    ctrl.execute_batch(
        "CREATE TRIGGER fail_del BEFORE DELETE ON chunks
         BEGIN SELECT RAISE(ABORT, 'simulated undo failure'); END;",
    )
    .unwrap();
    assert!(seg.undo().is_err());
    ctrl.execute_batch("DROP TRIGGER fail_del;").unwrap();
    assert!(seg.undo_history().can_undo());
    assert!(!seg.undo_history().can_redo());
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [8, 8, 8]).unwrap(),
        lbl.label_id
    );

    seg.undo().unwrap();
    assert_eq!(seg.pick_label_at(ch.id, 0, [8, 8, 8]).unwrap(), 0);
    assert!(seg.undo_history().can_redo());

    ctrl.execute_batch(
        "CREATE TRIGGER fail_ins BEFORE INSERT ON chunks
         BEGIN SELECT RAISE(ABORT, 'simulated redo failure'); END;",
    )
    .unwrap();
    assert!(seg.redo().is_err());
    ctrl.execute_batch("DROP TRIGGER fail_ins;").unwrap();
    assert!(seg.undo_history().can_redo());
    assert_eq!(seg.pick_label_at(ch.id, 0, [8, 8, 8]).unwrap(), 0);

    seg.redo().unwrap();
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [8, 8, 8]).unwrap(),
        lbl.label_id
    );

    let tr_path = dir.path().join("atomic_tracks.sqlite");
    let mut tracks = TracksStore::open(&tr_path).unwrap();
    let tch = tracks.create_channel("T").unwrap();
    let tr = tracks.create_track(tch.id, Some("Obj"), None).unwrap();
    tracks.set_point(tr.id, 0, [1.0, 2.0, 3.0]).unwrap();
    tracks.set_point(tr.id, 1, [4.0, 5.0, 6.0]).unwrap();
    tracks.delete_track(tr.id).unwrap();

    let tr_ctrl = Connection::open(&tr_path).unwrap();
    tr_ctrl
        .execute_batch(
            "CREATE TRIGGER fail_pt_ins BEFORE INSERT ON track_points
             BEGIN SELECT RAISE(ABORT, 'simulated point insert failure'); END;",
        )
        .unwrap();
    assert!(tracks.undo().is_err());
    tr_ctrl.execute_batch("DROP TRIGGER fail_pt_ins;").unwrap();
    assert!(tracks.get_track(tr.id).unwrap().is_none());
    assert!(tracks.can_undo());
    assert!(!tracks.can_redo());

    assert!(tracks.undo().unwrap());
    assert!(tracks.get_track(tr.id).unwrap().is_some());
    assert_eq!(tracks.points_for_track(tr.id).unwrap().len(), 2);

    let bad_lbl_db = dir.path().join("bad_lbl.sqlite");
    {
        let _ = SegmentationStore::open(&bad_lbl_db, [64, 64, 64], two_level_pyramid([64, 64, 64]))
            .unwrap();
        let c = Connection::open(&bad_lbl_db).unwrap();
        c.execute(
            "INSERT INTO channels (id, name, visible, opacity, read_only) VALUES (0, 'Bad', 1, 0.5, 0)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO labels (channel_id, label_id, name, r, g, b, visible, locked, sort_order)
             VALUES (0, 70000, 'Overflow', 1.0, 0.0, 0.0, 1, 0, 0)",
            [],
        )
        .unwrap();
    }
    let ch_before = seg.list_channels().unwrap().len();
    assert!(seg.import_sqlite(&bad_lbl_db, None, false).is_err());
    assert_eq!(seg.list_channels().unwrap().len(), ch_before);

    let bad_chunk_db = dir.path().join("bad_chunk.sqlite");
    {
        let _ =
            SegmentationStore::open(&bad_chunk_db, [64, 64, 64], two_level_pyramid([64, 64, 64]))
                .unwrap();
        let c = Connection::open(&bad_chunk_db).unwrap();
        c.execute(
            "INSERT INTO channels (id, name, visible, opacity, read_only) VALUES (0, 'BadChunk', 1, 0.5, 0)",
            [],
        )
        .unwrap();
        let short_blob = zstd::bulk::compress(&[1u8; 16], 1).unwrap();
        c.execute(
            "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data) VALUES (0, 0, 0, 0, 0, 0, ?1)",
            params![short_blob],
        )
        .unwrap();
    }
    assert!(seg.import_sqlite(&bad_chunk_db, None, false).is_err());
    assert_eq!(seg.list_channels().unwrap().len(), ch_before);
    assert!(seg.copy_channel(999_999, "Missing").is_err());
    assert_eq!(seg.list_channels().unwrap().len(), ch_before);
}

#[test]
fn monotonic_ids_across_copy_import_upsert_legacy_open_and_unknown_channel_rejection() {
    let dir = tempdir().unwrap();
    let dims = [64, 64, 64];
    let levels = two_level_pyramid(dims);

    let mut seg =
        SegmentationStore::open(&dir.path().join("mono.sqlite"), dims, levels.clone()).unwrap();
    let ch0 = seg.create_channel("Src").unwrap();
    let l1 = seg.allocate_label(ch0.id, Some("A")).unwrap();
    assert_eq!(l1.label_id, 1);

    let ch_copy = seg.copy_channel(ch0.id, "Copy").unwrap();
    seg.delete_label(ch_copy.id, l1.label_id, 1).unwrap();
    let copy_next = seg
        .allocate_label(ch_copy.id, Some("AfterCopyDel"))
        .unwrap();
    assert!(copy_next.label_id > l1.label_id);

    let saved = dir.path().join("saved_mono.sqlite");
    seg.save_atomic(&saved).unwrap();
    let mut seg2 =
        SegmentationStore::open(&dir.path().join("mono2.sqlite"), dims, levels.clone()).unwrap();
    let imp = seg2.import_sqlite(&saved, None, false).unwrap();
    seg2.delete_label(imp[0].id, l1.label_id, 1).unwrap();
    let imp_next = seg2.allocate_label(imp[0].id, Some("AfterImpDel")).unwrap();
    assert!(imp_next.label_id > l1.label_id);

    let ch_up = seg2.create_channel("UpsertCh").unwrap();
    seg2.upsert_label(&LabelInfo {
        channel_id: ch_up.id,
        label_id: 5,
        name: "Manual5".into(),
        color_srgb: [1.0, 0.0, 0.0],
        visible: true,
        locked: false,
        sort_order: 0,
    })
    .unwrap();
    seg2.delete_label(ch_up.id, 5, 1).unwrap();
    let up_next = seg2.allocate_label(ch_up.id, Some("AfterUpDel")).unwrap();
    assert!(up_next.label_id > 5);

    let ch_other = seg2.create_channel("Other").unwrap();
    let lo = seg2.allocate_label(ch_other.id, Some("Keep")).unwrap();
    let mut v_other = vec![0u16; LABEL_CHUNK_VOXELS];
    v_other[0] = lo.label_id;
    let mut e_other = HashMap::new();
    e_other.insert(
        LabelChunkKey {
            channel: ch_other.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        v_other,
    );
    seg2.apply_l0_edits("Paint Other", e_other).unwrap();
    seg2.delete_label(ch_up.id, up_next.label_id, 1).unwrap();
    assert!(seg2.undo_history().can_undo());

    seg2.delete_channel(ch_up.id).unwrap();
    assert!(
        seg2.upsert_label(&LabelInfo {
            channel_id: ch_up.id,
            label_id: 1,
            name: "Ghost".into(),
            color_srgb: [1.0, 1.0, 1.0],
            visible: true,
            locked: false,
            sort_order: 0,
        })
        .is_err()
    );
    assert!(!seg2.is_channel_dirty(ch_up.id));
    let mut ghost_edit = HashMap::new();
    ghost_edit.insert(
        LabelChunkKey {
            channel: ch_up.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        vec![1u16; LABEL_CHUNK_VOXELS],
    );
    assert!(seg2.apply_l0_edits("GhostEdit", ghost_edit).is_err());
    assert!(!seg2.is_channel_dirty(ch_up.id));

    let legacy_tr_path = dir.path().join("legacy_tracks.sqlite");
    {
        let c = Connection::open(&legacy_tr_path).unwrap();
        c.execute_batch(
            "CREATE TABLE track_channels (
                 id INTEGER PRIMARY KEY, name TEXT NOT NULL, visible INTEGER NOT NULL,
                 r REAL NOT NULL, g REAL NOT NULL, b REAL NOT NULL,
                 override_color INTEGER NOT NULL DEFAULT 0, point_radius REAL NOT NULL,
                 line_width REAL NOT NULL, trail_length INTEGER NOT NULL,
                 all_past INTEGER NOT NULL DEFAULT 0, show_past_centroids INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE tracks (
                 id INTEGER PRIMARY KEY, channel_id INTEGER NOT NULL, name TEXT NOT NULL,
                 visible INTEGER NOT NULL, locked INTEGER NOT NULL DEFAULT 0,
                 sort_order INTEGER NOT NULL DEFAULT 0, cr REAL, cg REAL, cb REAL, parent_id INTEGER
             );
             CREATE TABLE track_points (
                 track_id INTEGER NOT NULL, t INTEGER NOT NULL,
                 x REAL NOT NULL, y REAL NOT NULL, z REAL NOT NULL, PRIMARY KEY (track_id, t)
             );
             INSERT INTO track_channels VALUES (0, 'Legacy', 1, 1.0, 0.0, 0.0, 0, 1.5, 1.5, 10, 0, 0);
             INSERT INTO tracks VALUES (1, 0, 'Old', 1, 0, 0, NULL, NULL, NULL, NULL);",
        )
        .unwrap();
    }
    let mut legacy_tr = TracksStore::open(&legacy_tr_path).unwrap();
    legacy_tr.delete_track(1).unwrap();
    let new_tr = legacy_tr.create_track(0, Some("Fresh"), None).unwrap();
    assert!(new_tr.id > 1);
    assert!(legacy_tr.create_track(0, Some("BadP"), Some(999)).is_err());
    assert!(legacy_tr.delete_point(999, 0).is_err());

    let bad_tr_db = dir.path().join("bad_tracks_import.sqlite");
    {
        let _ = TracksStore::open(&bad_tr_db).unwrap();
        let c = Connection::open(&bad_tr_db).unwrap();
        c.execute_batch(
            "INSERT INTO track_channels VALUES (0, 'BadCycle', 1, 1.0, 0.0, 0.0, 0, 1.5, 1.5, 10, 0, 0);
             INSERT INTO tracks VALUES (1, 0, 'A', 1, 0, 0, NULL, NULL, NULL, 2);
             INSERT INTO tracks VALUES (2, 0, 'B', 1, 0, 0, NULL, NULL, NULL, 1);",
        )
        .unwrap();
    }
    let ch_count = legacy_tr.list_channels().unwrap().len();
    assert!(legacy_tr.import_sqlite(&bad_tr_db).is_err());
    assert_eq!(legacy_tr.list_channels().unwrap().len(), ch_count);
}
