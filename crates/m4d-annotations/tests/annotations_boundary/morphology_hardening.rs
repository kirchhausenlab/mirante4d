use m4d_annotations::{
    LABEL_CHUNK_VOXELS, LabelChunkKey, MorphOp, MorphologyParams, MorphologySnapshot,
    SegmentationStore, apply_morphology, apply_morphology_result, compute_morphology,
};
use m4d_format::LevelInfo;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;

fn single_lod(dims: [u32; 3]) -> Vec<LevelInfo> {
    vec![LevelInfo {
        dimensions_xyz: dims,
        scale_xyz: [1, 1, 1],
    }]
}

fn voxel_idx(x: usize, y: usize, z: usize) -> usize {
    (z * 64 + y) * 64 + x
}

fn brute_force_dilate(
    src: &HashSet<[i32; 3]>,
    dims: [i32; 3],
    radii: [f64; 3],
) -> HashSet<[i32; 3]> {
    let [nx, ny, nz] = dims;
    let [rx, ry, rz] = radii;
    let irx = if rx >= 1.0 - 1e-6 {
        rx.ceil() as i32
    } else {
        0
    };
    let iry = if ry >= 1.0 - 1e-6 {
        ry.ceil() as i32
    } else {
        0
    };
    let irz = if rz >= 1.0 - 1e-6 {
        rz.ceil() as i32
    } else {
        0
    };
    let inv = [
        1.0 / (rx * rx).max(1e-9),
        1.0 / (ry * ry).max(1e-9),
        1.0 / (rz * rz).max(1e-9),
    ];
    let mut offsets = Vec::new();
    for dz in -irz..=irz {
        for dy in -iry..=iry {
            for dx in -irx..=irx {
                let d = f64::from(dx * dx) * inv[0]
                    + f64::from(dy * dy) * inv[1]
                    + f64::from(dz * dz) * inv[2];
                if d <= 1.0 + 1e-9 {
                    offsets.push([dx, dy, dz]);
                }
            }
        }
    }
    let mut out = HashSet::new();
    for &[x, y, z] in src {
        for &[dx, dy, dz] in &offsets {
            let tx = x + dx;
            let ty = y + dy;
            let tz = z + dz;
            if tx >= 0 && ty >= 0 && tz >= 0 && tx < nx && ty < ny && tz < nz {
                out.insert([tx, ty, tz]);
            }
        }
    }
    out
}

fn brute_force_erode_neumann(
    src: &HashSet<[i32; 3]>,
    dims: [i32; 3],
    radii: [f64; 3],
) -> HashSet<[i32; 3]> {
    let [nx, ny, nz] = dims;
    let [rx, ry, rz] = radii;
    let irx = if rx >= 1.0 - 1e-6 {
        rx.ceil() as i32
    } else {
        0
    };
    let iry = if ry >= 1.0 - 1e-6 {
        ry.ceil() as i32
    } else {
        0
    };
    let irz = if rz >= 1.0 - 1e-6 {
        rz.ceil() as i32
    } else {
        0
    };
    let inv = [
        1.0 / (rx * rx).max(1e-9),
        1.0 / (ry * ry).max(1e-9),
        1.0 / (rz * rz).max(1e-9),
    ];
    let mut offsets = Vec::new();
    for dz in -irz..=irz {
        for dy in -iry..=iry {
            for dx in -irx..=irx {
                let d = f64::from(dx * dx) * inv[0]
                    + f64::from(dy * dy) * inv[1]
                    + f64::from(dz * dz) * inv[2];
                if d <= 1.0 + 1e-9 {
                    offsets.push([dx, dy, dz]);
                }
            }
        }
    }
    let mut out = HashSet::new();
    for &[x, y, z] in src {
        let mut keep = true;
        for &[dx, dy, dz] in &offsets {
            let tx = x + dx;
            let ty = y + dy;
            let tz = z + dz;
            if tx >= 0
                && ty >= 0
                && tz >= 0
                && tx < nx
                && ty < ny
                && tz < nz
                && !src.contains(&[tx, ty, tz])
            {
                keep = false;
                break;
            }
        }
        if keep {
            out.insert([x, y, z]);
        }
    }
    out
}

fn read_label_set(
    store: &mut SegmentationStore,
    ch: u32,
    dims: [u32; 3],
    label: u16,
) -> HashSet<[i32; 3]> {
    let mut out = HashSet::new();
    let [nx, ny, nz] = dims;
    for k in store.list_occupied_l0_chunks(ch, 0).unwrap() {
        let chunk = store.read_chunk(k).unwrap();
        let x0 = k.bx * 64;
        let y0 = k.by * 64;
        let z0 = k.bz * 64;
        for lz in 0..(nz.saturating_sub(z0).min(64)) {
            for ly in 0..(ny.saturating_sub(y0).min(64)) {
                for lx in 0..(nx.saturating_sub(x0).min(64)) {
                    if chunk[voxel_idx(lx as usize, ly as usize, lz as usize)] == label {
                        out.insert([(x0 + lx) as i32, (y0 + ly) as i32, (z0 + lz) as i32]);
                    }
                }
            }
        }
    }
    out
}

#[test]
fn edt_matches_bruteforce_oracle_under_anisotropic_and_2d_physical_radii() {
    let dir = tempdir().unwrap();
    let dims = [24u32, 24u32, 16u32];
    let dims_i = [24i32, 24i32, 16i32];
    let mut seg =
        SegmentationStore::open(&dir.path().join("oracle.sqlite"), dims, single_lod(dims)).unwrap();
    let ch = seg.create_channel("Oracle").unwrap();
    let l1 = seg.allocate_label(ch.id, Some("Shape")).unwrap();

    let mut base_vox = vec![0u16; LABEL_CHUNK_VOXELS];
    let mut base_set = HashSet::new();
    for z in 4..12u32 {
        for y in 6..18u32 {
            for x in 6..18u32 {
                let cavity =
                    (10..=13).contains(&x) && (10..=13).contains(&y) && (6..=9).contains(&z);
                if !cavity {
                    base_vox[voxel_idx(x as usize, y as usize, z as usize)] = l1.label_id;
                    base_set.insert([x as i32, y as i32, z as i32]);
                }
            }
        }
    }
    base_vox[voxel_idx(18, 12, 8)] = l1.label_id;
    base_set.insert([18, 12, 8]);
    let k0 = LabelChunkKey {
        channel: ch.id,
        t: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let mut edits = HashMap::new();
    edits.insert(k0, base_vox);
    seg.apply_l0_edits("Seed", edits).unwrap();

    for (spacing, radius, radii) in [
        ([0.25, 0.5, 1.0], 1.5, [6.0, 3.0, 1.5]),
        ([0.25, 0.25, 4.0], 0.5, [2.0, 2.0, 0.5]),
    ] {
        for op in [
            MorphOp::Dilate,
            MorphOp::Erode,
            MorphOp::Open,
            MorphOp::Close,
        ] {
            let expected = match op {
                MorphOp::Dilate => brute_force_dilate(&base_set, dims_i, radii),
                MorphOp::Erode => brute_force_erode_neumann(&base_set, dims_i, radii),
                MorphOp::Open => {
                    let e = brute_force_erode_neumann(&base_set, dims_i, radii);
                    brute_force_dilate(&e, dims_i, radii)
                }
                MorphOp::Close => {
                    let d = brute_force_dilate(&base_set, dims_i, radii);
                    let mut c = brute_force_erode_neumann(&d, dims_i, radii);
                    c.extend(base_set.iter().copied());
                    c
                }
            };
            apply_morphology(
                &mut seg,
                &MorphologyParams {
                    channel_id: ch.id,
                    t: 0,
                    target_label: l1.label_id,
                    op,
                    radius,
                    physical_radius: true,
                    spacing_um: spacing,
                    overwrite_others: true,
                },
            )
            .unwrap();
            let got = read_label_set(&mut seg, ch.id, dims, l1.label_id);
            assert_eq!(got, expected, "mismatch for op={op:?} radii={radii:?}");
            if op == MorphOp::Close {
                assert!(base_set.is_subset(&got));
            }
            if seg.undo_history().undo_len() > 1 {
                seg.undo().unwrap();
            }
        }
    }
}

#[test]
fn neumann_borders_preserve_2d_thin_stacks_and_close_preserves_subset_and_locks() {
    let dir = tempdir().unwrap();

    let dims2d = [32u32, 32u32, 1u32];
    let mut seg2d =
        SegmentationStore::open(&dir.path().join("s2d.sqlite"), dims2d, single_lod(dims2d))
            .unwrap();
    let ch2d = seg2d.create_channel("S2D").unwrap();
    let l1 = seg2d.allocate_label(ch2d.id, Some("Cell")).unwrap();
    let mut v2d = vec![0u16; LABEL_CHUNK_VOXELS];
    for y in 0..16usize {
        for x in 0..16usize {
            v2d[voxel_idx(x, y, 0)] = l1.label_id;
        }
    }
    v2d[voxel_idx(8, 8, 0)] = 0;
    let mut e2d = HashMap::new();
    e2d.insert(
        LabelChunkKey {
            channel: ch2d.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        v2d,
    );
    seg2d.apply_l0_edits("Seed", e2d).unwrap();
    for op in [MorphOp::Erode, MorphOp::Open, MorphOp::Close] {
        apply_morphology(
            &mut seg2d,
            &MorphologyParams {
                channel_id: ch2d.id,
                t: 0,
                target_label: l1.label_id,
                op,
                radius: 2.0,
                physical_radius: false,
                spacing_um: [1.0, 1.0, 1.0],
                overwrite_others: false,
            },
        )
        .unwrap();
        assert_eq!(
            seg2d.pick_label_at(ch2d.id, 0, [0, 0, 0]).unwrap(),
            l1.label_id
        );
        if op == MorphOp::Close {
            assert_eq!(
                seg2d.pick_label_at(ch2d.id, 0, [8, 8, 0]).unwrap(),
                l1.label_id
            );
        }
        seg2d.undo().unwrap();
    }

    let dims_thin = [32u32, 32u32, 3u32];
    let mut seg_thin = SegmentationStore::open(
        &dir.path().join("thin.sqlite"),
        dims_thin,
        single_lod(dims_thin),
    )
    .unwrap();
    let cht = seg_thin.create_channel("Thin").unwrap();
    let lt = seg_thin.allocate_label(cht.id, Some("Col")).unwrap();
    let mut vt = vec![0u16; LABEL_CHUNK_VOXELS];
    for z in 0..3usize {
        for y in 10..20usize {
            for x in 10..20usize {
                vt[voxel_idx(x, y, z)] = lt.label_id;
            }
        }
    }
    let mut et = HashMap::new();
    et.insert(
        LabelChunkKey {
            channel: cht.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        vt,
    );
    seg_thin.apply_l0_edits("Seed", et).unwrap();
    apply_morphology(
        &mut seg_thin,
        &MorphologyParams {
            channel_id: cht.id,
            t: 0,
            target_label: lt.label_id,
            op: MorphOp::Erode,
            radius: 3.0,
            physical_radius: false,
            spacing_um: [1.0, 1.0, 1.0],
            overwrite_others: false,
        },
    )
    .unwrap();
    assert_eq!(
        seg_thin.pick_label_at(cht.id, 0, [15, 15, 0]).unwrap(),
        lt.label_id
    );
    assert_eq!(
        seg_thin.pick_label_at(cht.id, 0, [15, 15, 2]).unwrap(),
        lt.label_id
    );

    let dims = [32u32, 32u32, 16u32];
    let mut seg = SegmentationStore::open(
        &dir.path().join("close_lock.sqlite"),
        dims,
        single_lod(dims),
    )
    .unwrap();
    let ch = seg.create_channel("CloseLock").unwrap();
    let la = seg.allocate_label(ch.id, Some("A")).unwrap();
    let mut lb = seg.allocate_label(ch.id, Some("Locked")).unwrap();
    lb.locked = true;
    seg.upsert_label(&lb).unwrap();
    let lc = seg.allocate_label(ch.id, Some("Unlocked")).unwrap();
    let mut v = vec![0u16; LABEL_CHUNK_VOXELS];
    let mut orig_a = HashSet::new();
    for z in 4..10usize {
        for y in 8..16usize {
            for x in 8..16usize {
                if (x, y, z) == (12, 12, 7) {
                    continue;
                }
                if (x, y, z) == (11, 12, 7) {
                    v[voxel_idx(x, y, z)] = lb.label_id;
                    continue;
                }
                v[voxel_idx(x, y, z)] = la.label_id;
                orig_a.insert([x as i32, y as i32, z as i32]);
            }
        }
        v[voxel_idx(16, 12, z)] = lc.label_id;
    }
    let mut edits = HashMap::new();
    edits.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        v,
    );
    seg.apply_l0_edits("Seed", edits).unwrap();
    apply_morphology(
        &mut seg,
        &MorphologyParams {
            channel_id: ch.id,
            t: 0,
            target_label: la.label_id,
            op: MorphOp::Close,
            radius: 2.0,
            physical_radius: false,
            spacing_um: [1.0, 1.0, 1.0],
            overwrite_others: false,
        },
    )
    .unwrap();
    let after_a = read_label_set(&mut seg, ch.id, dims, la.label_id);
    assert!(orig_a.is_subset(&after_a));
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [12, 12, 7]).unwrap(),
        la.label_id
    );
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [11, 12, 7]).unwrap(),
        lb.label_id
    );
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [16, 12, 7]).unwrap(),
        lc.label_id
    );
}

#[test]
fn sparse_large_volume_cross_chunk_radius_cancel_and_live_lock_recheck() {
    let dir = tempdir().unwrap();
    let big_dims = [2048u32, 2048u32, 512u32];
    let mut seg = SegmentationStore::open(
        &dir.path().join("sparse.sqlite"),
        big_dims,
        single_lod(big_dims),
    )
    .unwrap();
    let ch = seg.create_channel("Sparse").unwrap();
    let la = seg.allocate_label(ch.id, Some("A")).unwrap();

    let mut c0 = vec![0u16; LABEL_CHUNK_VOXELS];
    let mut c1 = vec![0u16; LABEL_CHUNK_VOXELS];
    for z in 10..20usize {
        for y in 10..20usize {
            for x in 10..20usize {
                c0[voxel_idx(x, y, z)] = la.label_id;
                c1[voxel_idx(x, y, z)] = la.label_id;
            }
        }
    }
    let mut edits = HashMap::new();
    edits.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        c0,
    );
    edits.insert(
        LabelChunkKey {
            channel: ch.id,
            t: 0,
            lod: 0,
            bx: 31,
            by: 31,
            bz: 7,
        },
        c1,
    );
    seg.apply_l0_edits("Seed", edits).unwrap();

    apply_morphology(
        &mut seg,
        &MorphologyParams {
            channel_id: ch.id,
            t: 0,
            target_label: la.label_id,
            op: MorphOp::Dilate,
            radius: 4.0,
            physical_radius: false,
            spacing_um: [1.0, 1.0, 1.0],
            overwrite_others: true,
        },
    )
    .unwrap();
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [6, 15, 15]).unwrap(),
        la.label_id
    );
    assert_eq!(
        seg.pick_label_at(ch.id, 0, [31 * 64 + 6, 31 * 64 + 15, 7 * 64 + 15])
            .unwrap(),
        la.label_id
    );

    let dims_x = [128u32, 64u32, 64u32];
    let mut seg_x = SegmentationStore::open(
        &dir.path().join("xchunk.sqlite"),
        dims_x,
        single_lod(dims_x),
    )
    .unwrap();
    let chx = seg_x.create_channel("XChunk").unwrap();
    let lx = seg_x.allocate_label(chx.id, Some("X")).unwrap();
    let mut vx = vec![0u16; LABEL_CHUNK_VOXELS];
    vx[voxel_idx(60, 32, 32)] = lx.label_id;
    let mut ex = HashMap::new();
    ex.insert(
        LabelChunkKey {
            channel: chx.id,
            t: 0,
            lod: 0,
            bx: 0,
            by: 0,
            bz: 0,
        },
        vx,
    );
    seg_x.apply_l0_edits("Seed", ex).unwrap();
    let params_x = MorphologyParams {
        channel_id: chx.id,
        t: 0,
        target_label: lx.label_id,
        op: MorphOp::Dilate,
        radius: 32.0,
        physical_radius: false,
        spacing_um: [1.0, 1.0, 1.0],
        overwrite_others: true,
    };
    let snap = MorphologySnapshot::from_store(&mut seg_x, &params_x).unwrap();
    let canceled =
        compute_morphology(&snap, &params_x, Some(&AtomicBool::new(true)), None).unwrap();
    assert!(canceled.canceled);
    assert!(
        apply_morphology_result(&mut seg_x, &params_x, &canceled)
            .unwrap()
            .dirty_chunks
            .is_empty()
    );

    let mut lb_ch = seg_x.allocate_label(chx.id, Some("LockB")).unwrap();
    let mut lock_b = vec![0u16; LABEL_CHUNK_VOXELS];
    lock_b[voxel_idx(10, 32, 32)] = lb_ch.label_id;
    let mut lb_edits = HashMap::new();
    lb_edits.insert(
        LabelChunkKey {
            channel: chx.id,
            t: 0,
            lod: 0,
            bx: 1,
            by: 0,
            bz: 0,
        },
        lock_b,
    );
    seg_x.apply_l0_edits("SeedB", lb_edits).unwrap();
    let delta = compute_morphology(&snap, &params_x, None, None).unwrap();
    lb_ch.locked = true;
    seg_x.upsert_label(&lb_ch).unwrap();
    apply_morphology_result(&mut seg_x, &params_x, &delta).unwrap();
    assert_eq!(
        seg_x.pick_label_at(chx.id, 0, [92, 32, 32]).unwrap(),
        lx.label_id
    );
    assert_eq!(seg_x.pick_label_at(chx.id, 0, [93, 32, 32]).unwrap(), 0);
    assert_eq!(
        seg_x.pick_label_at(chx.id, 0, [74, 32, 32]).unwrap(),
        lb_ch.label_id
    );
}
