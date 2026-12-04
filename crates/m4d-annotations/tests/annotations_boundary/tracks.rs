use crate::create_test_m4d;
use m4d_annotations::{
    BrushParams, BrushShape, ConnectedFillParams, FillCriterion, FillScope, SegmentationStore,
    TiffExportLayout, TracksStore, apply_brush_stroke, connected_fill,
    convert_segmentation_to_tracks, erase_connected_component, expand_or_shrink_label,
    export_labels_tiff_range, export_tracks_csv, import_tracks_csv,
};
use m4d_format::PackageReader;
use std::collections::HashSet;
use std::path::Path;
use tempfile::tempdir;

#[test]
fn external_trackmate_and_napari_csv_goldens_import_accurately() {
    let dir = tempdir().unwrap();
    let mut tracks = TracksStore::open(&dir.path().join("csv_goldens.sqlite")).unwrap();
    let goldens = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens");

    let (tm_ch, tm_n) =
        import_tracks_csv(&mut tracks, &goldens.join("trackmate.csv"), "TrackMate").unwrap();
    assert_eq!(tm_n, 4);
    assert_eq!(tracks.list_tracks(tm_ch.id).unwrap().len(), 2);
    let tm_pts = tracks.points_for_channel(tm_ch.id).unwrap();
    assert!(tm_pts.iter().any(|p| p.t == 0
        && (p.x - 12.5).abs() < 1e-6
        && (p.y - 24.25).abs() < 1e-6
        && (p.z - 6.0).abs() < 1e-6));
    assert!(
        tm_pts
            .iter()
            .any(|p| p.t == 1 && (p.x - 41.25).abs() < 1e-6 && (p.z - 13.0).abs() < 1e-6)
    );

    let (nap_ch, nap_n) =
        import_tracks_csv(&mut tracks, &goldens.join("napari.csv"), "Napari").unwrap();
    assert_eq!(nap_n, 4);
    assert_eq!(tracks.list_tracks(nap_ch.id).unwrap().len(), 2);
    let nap_pts = tracks.points_for_channel(nap_ch.id).unwrap();
    assert!(nap_pts.iter().any(|p| p.t == 2
        && (p.x - 11.25).abs() < 1e-6
        && (p.y - 21.0).abs() < 1e-6
        && (p.z - 5.5).abs() < 1e-6));
    assert!(nap_pts.iter().any(|p| p.t == 1
        && (p.x - 22.0).abs() < 1e-6
        && (p.y - 30.0).abs() < 1e-6
        && (p.z - 8.0).abs() < 1e-6));
}

#[test]
fn locks_reorder_erase_component_copy_read_only_import_tracks_undo_and_subset_conversion() {
    let dir = tempdir().unwrap();
    let pkg_path = create_test_m4d(dir.path());
    let reader = PackageReader::open(&pkg_path).unwrap();

    let mut seg = SegmentationStore::open(
        &dir.path().join("s1.sqlite"),
        reader.manifest().dimensions_xyz,
        reader.manifest().levels.clone(),
    )
    .unwrap();
    let ch = seg.create_channel("Cells").unwrap();
    let mut l1 = seg.allocate_label(ch.id, Some("A")).unwrap();
    let l2 = seg.allocate_label(ch.id, Some("B")).unwrap();

    seg.reorder_label(ch.id, l2.label_id, -1).unwrap();
    let ordered = seg.list_labels(ch.id).unwrap();
    assert_eq!(
        (ordered[0].label_id, ordered[1].label_id),
        (l2.label_id, l1.label_id)
    );

    apply_brush_stroke(
        &mut seg,
        &BrushParams {
            channel_id: ch.id,
            t: 0,
            label_id: l1.label_id,
            shape: BrushShape::Sphere3D,
            radius_voxels: 2.0,
            spacing_um: [1.0, 1.0, 1.0],
            physical_radius: false,
            only_unlabeled: false,
            erase_only_label: None,
        },
        &[[20.0, 20.0, 20.0]],
    )
    .unwrap();
    l1.locked = true;
    seg.upsert_label(&l1).unwrap();
    apply_brush_stroke(
        &mut seg,
        &BrushParams {
            channel_id: ch.id,
            t: 0,
            label_id: 0,
            shape: BrushShape::Sphere3D,
            radius_voxels: 3.0,
            spacing_um: [1.0, 1.0, 1.0],
            physical_radius: false,
            only_unlabeled: false,
            erase_only_label: None,
        },
        &[[20.0, 20.0, 20.0]],
    )
    .unwrap();
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [20, 20, 20]).unwrap(),
        l1.label_id
    );

    let fill_rad = connected_fill(
        &mut seg,
        &reader,
        &ConnectedFillParams {
            seg_channel_id: ch.id,
            source_channel: 0,
            t: 0,
            label_id: l2.label_id,
            seed_voxel: [15, 15, 15],
            seed_ray_voxel: None,
            criterion: FillCriterion::Relative {
                percent: 50.0,
                stored_min: 0.0,
                stored_max: 65535.0,
                invert: false,
            },
            max_radius_voxels: Some(2),
            scope: FillScope::Volume3D,
            only_unlabeled: true,
            max_voxels: Some(50_000),
        },
    )
    .unwrap();
    assert!(fill_rad.filled_voxels > 0 && fill_rad.filled_voxels < 100);

    expand_or_shrink_label(&mut seg, ch.id, 0, l2.label_id, 1, false).unwrap();
    let erased = erase_connected_component(
        &mut seg,
        ch.id,
        0,
        [15, 15, 15],
        Some(l2.label_id),
        FillScope::Volume3D,
        Some(50_000),
    )
    .unwrap();
    assert!(erased.filled_voxels > fill_rad.filled_voxels);
    assert_eq!(seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(), 0);
    seg.undo().unwrap();
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [15, 15, 15]).unwrap(),
        l2.label_id
    );

    let slices_dir = dir.path().join("slices2d");
    let slice_count = export_labels_tiff_range(
        &mut seg,
        ch.id,
        0,
        0,
        TiffExportLayout::Slices2D,
        &slices_dir,
        "lbl",
    )
    .unwrap();
    assert_eq!(slice_count, 64);
    assert!(slices_dir.join("lbl_z0015.tif").exists());

    let copied = seg.copy_channel(ch.id, "Cells Copy").unwrap();
    assert_eq!(
        seg.pick_label_at(copied.id, 0, [15, 15, 15]).unwrap(),
        l2.label_id
    );

    let saved = dir.path().join("saved_ro.sqlite");
    seg.save_atomic(&saved).unwrap();
    let mut seg2 = SegmentationStore::open(
        &dir.path().join("s2.sqlite"),
        reader.manifest().dimensions_xyz,
        reader.manifest().levels.clone(),
    )
    .unwrap();
    let imported = seg2.import_sqlite(&saved, Some("Packaged"), true).unwrap();
    assert!(imported[0].read_only);
    assert_eq!(
        seg2.pick_label_at(imported[0].id, 0, [15, 15, 15]).unwrap(),
        l2.label_id
    );

    let mut tracks = TracksStore::open(&dir.path().join("tr.sqlite")).unwrap();
    let full_conv = convert_segmentation_to_tracks(
        &mut seg,
        &mut tracks,
        ch.id,
        2,
        [0.5, 0.5, 1.0],
        "FromSeg",
        None,
    )
    .unwrap();
    assert_eq!((full_conv.track_count, full_conv.point_count), (2, 2));
    let pts = tracks.points_for_channel(full_conv.channel.id).unwrap();
    let p_cube = pts.iter().find(|p| (p.z - 15.5).abs() < 1.0).unwrap();
    assert!((p_cube.x - 7.75).abs() < 0.5 && (p_cube.y - 7.75).abs() < 0.5);

    let tr = tracks
        .create_track(full_conv.channel.id, Some("Manual"), None)
        .unwrap();
    tracks.set_point(tr.id, 0, [1.0, 2.0, 3.0]).unwrap();
    assert!(tracks.undo().unwrap());
    assert_eq!(tracks.points_for_track(tr.id).unwrap().len(), 0);
    assert!(tracks.redo().unwrap());
    assert_eq!(tracks.points_for_track(tr.id).unwrap().len(), 1);

    let csv_path = dir.path().join("tracks.csv");
    assert_eq!(
        export_tracks_csv(&tracks, full_conv.channel.id, &csv_path).unwrap(),
        3
    );
    let (imp_ch, imp_n) = import_tracks_csv(&mut tracks, &csv_path, "Imported").unwrap();
    assert_eq!(imp_n, 3);
    assert_eq!(tracks.points_for_channel(imp_ch.id).unwrap().len(), 3);

    let mut only_l2 = HashSet::new();
    only_l2.insert(l2.label_id);
    let sub = convert_segmentation_to_tracks(
        &mut seg,
        &mut tracks,
        ch.id,
        2,
        [0.5, 0.5, 1.0],
        "OnlyB",
        Some(&only_l2),
    )
    .unwrap();
    assert_eq!(sub.track_count, 1);

    let saved_tr = dir.path().join("tr_saved.sqlite");
    tracks.save_atomic(&saved_tr).unwrap();
    let mut tracks2 = TracksStore::open(&dir.path().join("tr2.sqlite")).unwrap();
    let imp_tr = tracks2.import_sqlite(&saved_tr).unwrap();
    assert_eq!(imp_tr.len(), 3);
    assert_eq!(tracks2.list_tracks(imp_tr[2].id).unwrap().len(), 1);
}
