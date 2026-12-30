use glam::DVec3;
use m4d_format::{GlassReference, PackageReader, ReferenceAxis};
use m4d_packaging::{
    BackgroundMaskConfig, PackagingConfig, PackagingError, SourceDataset, detect_glass_reference,
    run_packaging,
};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::{Gray16, Gray32Float};

fn write_u16_stack(
    path: &Path,
    nx: u32,
    ny: u32,
    nz: u32,
    pixel_fn: impl Fn(u32, u32, u32) -> u16,
) {
    let f = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(f)).unwrap();
    let mut buf = vec![0u16; (nx * ny) as usize];
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                buf[(y * nx + x) as usize] = pixel_fn(x, y, z);
            }
        }
        enc.write_image::<Gray16>(nx, ny, &buf).unwrap();
    }
}

fn write_f32_stack(
    path: &Path,
    nx: u32,
    ny: u32,
    nz: u32,
    pixel_fn: impl Fn(u32, u32, u32) -> f32,
) {
    let f = File::create(path).unwrap();
    let mut enc = TiffEncoder::new(BufWriter::new(f)).unwrap();
    let mut buf = vec![0f32; (nx * ny) as usize];
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                buf[(y * nx + x) as usize] = pixel_fn(x, y, z);
            }
        }
        enc.write_image::<Gray32Float>(nx, ny, &buf).unwrap();
    }
}

fn make_slab_stack(
    path: &Path,
    dims: [u32; 3],
    spacing: [f64; 3],
    expected: GlassReference,
    half_thickness_um: f64,
    pad_val: u16,
) {
    let q_inv = expected.to_rotation_quat().inverse();
    let center = DVec3::new(
        f64::from(dims[0]) * spacing[0] * 0.5,
        f64::from(dims[1]) * spacing[1] * 0.5,
        f64::from(dims[2]) * spacing[2] * 0.5,
    );
    write_u16_stack(path, dims[0], dims[1], dims[2], |x, y, z| {
        let p = DVec3::new(
            (f64::from(x) + 0.5) * spacing[0],
            (f64::from(y) + 0.5) * spacing[1],
            (f64::from(z) + 0.5) * spacing[2],
        ) - center;
        let local = q_inv * p;
        let coord = match expected.axis {
            ReferenceAxis::X | ReferenceAxis::Y => local.z,
            ReferenceAxis::Z => local.y,
        };
        if coord.abs() <= half_thickness_um {
            500 + ((x + y + z) % 200) as u16
        } else {
            pad_val
        }
    });
}

#[test]
fn detect_glass_reference_recovers_xz_yz_xy_anisotropic_and_subsampled_slabs() {
    let dir = tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let bg = BackgroundMaskConfig {
        values: vec![0.0],
        ..Default::default()
    };
    let llsm_sp = [0.104, 0.104, 0.300];

    struct SlabCase {
        name: &'static str,
        dims: [u32; 3],
        sp: [f64; 3],
        axis: ReferenceAxis,
        angle_deg: f64,
        half_thick: f64,
    }

    let cases = [
        SlabCase {
            name: "xz_pos.tif",
            dims: [160, 40, 80],
            sp: llsm_sp,
            axis: ReferenceAxis::Y,
            angle_deg: 31.8,
            half_thick: 3.0,
        },
        SlabCase {
            name: "xz_neg.tif",
            dims: [160, 40, 80],
            sp: llsm_sp,
            axis: ReferenceAxis::Y,
            angle_deg: -32.5,
            half_thick: 3.0,
        },
        SlabCase {
            name: "yz_pos.tif",
            dims: [40, 160, 80],
            sp: llsm_sp,
            axis: ReferenceAxis::X,
            angle_deg: 28.4,
            half_thick: 3.0,
        },
        SlabCase {
            name: "xy_pos.tif",
            dims: [128, 128, 16],
            sp: [0.2, 0.2, 0.5],
            axis: ReferenceAxis::Z,
            angle_deg: 22.0,
            half_thick: 4.0,
        },
        SlabCase {
            name: "subsampled_z.tif",
            dims: [160, 24, 120],
            sp: llsm_sp,
            axis: ReferenceAxis::Y,
            angle_deg: 31.8,
            half_thick: 3.5,
        },
        SlabCase {
            name: "shallow_64.tif",
            dims: [64, 24, 64],
            sp: llsm_sp,
            axis: ReferenceAxis::Y,
            angle_deg: 15.0,
            half_thick: 2.2,
        },
    ];

    for SlabCase {
        name,
        dims,
        sp,
        axis,
        angle_deg,
        half_thick,
    } in cases
    {
        let path = dir.path().join(name);
        let expected = GlassReference {
            axis,
            angle_deg,
            flip_z: false,
        };
        make_slab_stack(&path, dims, sp, expected, half_thick, 0);
        let (ds, _) = SourceDataset::open(&path).unwrap();
        let got = detect_glass_reference(&ds, 0, &bg, Some(sp), &cancel)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: expected glass reference detection"));
        assert_eq!(got.axis, axis, "{name}: wrong axis");
        assert!(!got.flip_z, "{name}: auto-detect flip_z must be false");
        assert!(
            (got.angle_deg - angle_deg).abs() < 0.5,
            "{name}: got {:.3}°, expected {:.3}°",
            got.angle_deg,
            angle_deg
        );

        let q_det_inv = got.to_rotation_quat().inverse();
        let q_exp = expected.to_rotation_quat();
        let dir_on_plane = match axis {
            ReferenceAxis::Y => q_exp * DVec3::X,
            ReferenceAxis::X => q_exp * DVec3::Y,
            ReferenceAxis::Z => q_exp * DVec3::X,
        };
        let p0 = DVec3::ZERO;
        let p1 = dir_on_plane * 20.0;
        let n_delta = match axis {
            ReferenceAxis::X | ReferenceAxis::Y => ((q_det_inv * p1).z - (q_det_inv * p0).z).abs(),
            ReferenceAxis::Z => ((q_det_inv * p1).y - (q_det_inv * p0).y).abs(),
        };
        assert!(
            n_delta < 0.2,
            "{name}: boundary normal drift {n_delta:.4} µm over 20 µm span"
        );
    }
}

#[test]
fn detect_glass_reference_handles_rotated_cuboid_seeds_only_and_nan() {
    let dir = tempdir().unwrap();
    let cancel = AtomicBool::new(false);

    let cuboid_path = dir.path().join("rotated_cuboid.tif");
    let expected = GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: 15.0,
        flip_z: false,
    };
    let q_inv = expected.to_rotation_quat().inverse();
    let sp = [1.0, 1.0, 1.0];
    let dims = [128u32, 24, 128];
    let center = DVec3::new(64.0, 12.0, 64.0);
    write_u16_stack(&cuboid_path, dims[0], dims[1], dims[2], |x, y, z| {
        let p = DVec3::new(f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5) - center;
        let local = q_inv * p;
        if local.x.abs() <= 48.0 && local.z.abs() <= 16.0 {
            800
        } else {
            0
        }
    });
    let (ds_cub, _) = SourceDataset::open(&cuboid_path).unwrap();
    let got_cub = detect_glass_reference(
        &ds_cub,
        0,
        &BackgroundMaskConfig {
            values: vec![0.0],
            ..Default::default()
        },
        Some(sp),
        &cancel,
    )
    .unwrap()
    .expect("rotated cuboid should detect long coverslip face");
    assert_eq!(got_cub.axis, ReferenceAxis::Y);
    assert!(
        (got_cub.angle_deg - 15.0).abs() < 0.5,
        "rotated cuboid picked {:.2}° instead of 15.0°",
        got_cub.angle_deg
    );

    let seeds_path = dir.path().join("seeds_only_wide_xy.tif");
    let xy_expected = GlassReference {
        axis: ReferenceAxis::Z,
        angle_deg: 24.0,
        flip_z: false,
    };
    make_slab_stack(
        &seeds_path,
        [300, 128, 12],
        [1.0, 1.0, 1.0],
        xy_expected,
        22.0,
        77,
    );
    let (ds_seeds, _) = SourceDataset::open(&seeds_path).unwrap();
    let got_seeds = detect_glass_reference(
        &ds_seeds,
        0,
        &BackgroundMaskConfig {
            seeds: vec![[299, 0, 6]],
            ..Default::default()
        },
        Some([1.0, 1.0, 1.0]),
        &cancel,
    )
    .unwrap()
    .expect("seeds-only mask on >256 wide XY should detect");
    assert_eq!(got_seeds.axis, ReferenceAxis::Z);
    assert!((got_seeds.angle_deg - 24.0).abs() < 0.5);

    let nan_path = dir.path().join("nan_slab.tif");
    let nan_expected = GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: -29.0,
        flip_z: false,
    };
    let q_nan_inv = nan_expected.to_rotation_quat().inverse();
    let nan_sp = [0.2, 0.2, 0.4];
    let nan_dims = [96u32, 20, 64];
    let nan_center = DVec3::new(
        f64::from(nan_dims[0]) * nan_sp[0] * 0.5,
        f64::from(nan_dims[1]) * nan_sp[1] * 0.5,
        f64::from(nan_dims[2]) * nan_sp[2] * 0.5,
    );
    write_f32_stack(
        &nan_path,
        nan_dims[0],
        nan_dims[1],
        nan_dims[2],
        |x, y, z| {
            let p = DVec3::new(
                (f64::from(x) + 0.5) * nan_sp[0],
                (f64::from(y) + 0.5) * nan_sp[1],
                (f64::from(z) + 0.5) * nan_sp[2],
            ) - nan_center;
            if (q_nan_inv * p).z.abs() <= 3.5 {
                120.0
            } else {
                f32::NAN
            }
        },
    );
    let (ds_nan, _) = SourceDataset::open(&nan_path).unwrap();
    let got_nan = detect_glass_reference(
        &ds_nan,
        0,
        &BackgroundMaskConfig {
            remove_nonfinite: true,
            ..Default::default()
        },
        Some(nan_sp),
        &cancel,
    )
    .unwrap()
    .expect("NaN-padded slab should detect");
    assert_eq!(got_nan.axis, ReferenceAxis::Y);
    assert!((got_nan.angle_deg - (-29.0)).abs() < 0.5);
}

#[test]
fn detect_glass_reference_rejects_unmasked_axis_aligned_spheres_and_ellipsoids() {
    let dir = tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let bg = BackgroundMaskConfig {
        values: vec![0.0],
        ..Default::default()
    };

    let unmasked_path = dir.path().join("unmasked.tif");
    write_u16_stack(&unmasked_path, 48, 48, 48, |x, y, z| {
        100 + ((x + y + z) % 50) as u16
    });
    let (ds_un, _) = SourceDataset::open(&unmasked_path).unwrap();
    assert_eq!(
        detect_glass_reference(&ds_un, 0, &bg, Some([1.0, 1.0, 1.0]), &cancel).unwrap(),
        None
    );
    assert_eq!(
        detect_glass_reference(
            &ds_un,
            0,
            &BackgroundMaskConfig::default(),
            Some([1.0, 1.0, 1.0]),
            &cancel
        )
        .unwrap(),
        None
    );

    let box_path = dir.path().join("axis_box.tif");
    write_u16_stack(&box_path, 64, 64, 64, |x, y, z| {
        if (12..52).contains(&x) && (12..52).contains(&y) && (12..52).contains(&z) {
            500
        } else {
            0
        }
    });
    let (ds_box, _) = SourceDataset::open(&box_path).unwrap();
    assert_eq!(
        detect_glass_reference(&ds_box, 0, &bg, Some([1.0, 1.0, 1.0]), &cancel).unwrap(),
        None
    );

    let sphere_path = dir.path().join("sphere_128.tif");
    write_u16_stack(&sphere_path, 128, 128, 128, |x, y, z| {
        let dx = f64::from(x) + 0.5 - 64.0;
        let dy = f64::from(y) + 0.5 - 64.0;
        let dz = f64::from(z) + 0.5 - 64.0;
        if dx * dx + dy * dy + dz * dz <= 55.0 * 55.0 {
            600
        } else {
            0
        }
    });
    let (ds_sph, _) = SourceDataset::open(&sphere_path).unwrap();
    assert_eq!(
        detect_glass_reference(&ds_sph, 0, &bg, Some([1.0, 1.0, 1.0]), &cancel).unwrap(),
        None,
        "sphere must not false-positive as a tilted coverslip"
    );

    let ellip_path = dir.path().join("ellipsoid_aniso.tif");
    write_u16_stack(&ellip_path, 128, 128, 128, |x, y, z| {
        let dx = (f64::from(x) + 0.5 - 64.0) / 55.0;
        let dy = (f64::from(y) + 0.5 - 64.0) / 50.0;
        let dz = (f64::from(z) + 0.5 - 64.0) / 30.0;
        if dx * dx + dy * dy + dz * dz <= 1.0 {
            600
        } else {
            0
        }
    });
    let (ds_ell, _) = SourceDataset::open(&ellip_path).unwrap();
    assert_eq!(
        detect_glass_reference(&ds_ell, 0, &bg, Some([0.104, 0.104, 0.300]), &cancel).unwrap(),
        None,
        "anisotropic ellipsoid must not false-positive as a tilted coverslip"
    );
}

#[test]
fn run_packaging_persists_valid_glass_reference_and_rejects_invalid() {
    let dir = tempdir().unwrap();
    let tif = dir.path().join("src.tif");
    write_u16_stack(&tif, 32, 32, 32, |x, y, z| 100 + ((x + y + z) % 40) as u16);

    let cancel = Arc::new(AtomicBool::new(false));
    let mut bad_cfg = PackagingConfig::default_for(tif.clone(), dir.path().join("bad.m4d"));
    bad_cfg.glass_reference = Some(GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: 120.0,
        flip_z: false,
    });
    assert!(matches!(
        run_packaging(&bad_cfg, &cancel, None).unwrap_err(),
        PackagingError::InvalidConfig(_)
    ));

    let dest = dir.path().join("good.m4d");
    let mut cfg = PackagingConfig::default_for(tif, dest.clone());
    cfg.glass_reference = Some(GlassReference {
        axis: ReferenceAxis::Y,
        angle_deg: 31.8,
        flip_z: true,
    });
    let out = run_packaging(&cfg, &cancel, None).unwrap();
    assert_eq!(out.manifest.glass_reference, cfg.glass_reference);

    let reader = PackageReader::open(&dest).unwrap();
    assert_eq!(reader.manifest().glass_reference, cfg.glass_reference);
}
