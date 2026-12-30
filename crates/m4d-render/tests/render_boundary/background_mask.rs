use crate::pipelines::base_app;
use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_MASK_WORDS, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo,
    EncodedBrickKind, EncodedBrickPayload, FORMAT_VERSION, IntensityType, Manifest, PackageReader,
    PackageWriter, PhysicalUnit, compute_anisotropy_aware_levels, encode_masked_brick_u8,
};
use m4d_render::{
    CameraView, ClipBounds, Filtering, JitterMode, OffscreenTarget, Projection, RenderMode,
    ScalarAtlas, SlicePlane, SliceRenderArgs, VolumeRenderArgs, VolumeRenderParams, VolumeRenderer,
    pick_slice_voxel, pick_volume_ray,
};
use std::path::Path;
use tempfile::tempdir;
use uuid::Uuid;

fn build_masked_void_and_boundary_pkg(dir: &Path) -> std::path::PathBuf {
    let dest = dir.join("masked_scene.m4d");
    let dims = [128, 64, 64];
    let levels = compute_anisotropy_aware_levels(dims, Some([1.0, 1.0, 1.0]));
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "MaskedScene".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels,
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [120.0, 220.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };

    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let void_payload = EncodedBrickPayload {
        kind: EncodedBrickKind::Void,
        bytes: None,
        min_val: 0,
        max_val: 0,
    };
    writer
        .write_encoded_brick(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &void_payload,
        )
        .unwrap();

    let mut mask = Box::new([0u32; BRICK_MASK_WORDS]);
    let mut vox = vec![160u8; BRICK_PAYLOAD_VOXELS];
    for z in 0..64usize {
        for y in 0..64usize {
            for x in 0..64usize {
                let dx = x as f32 - 32.0;
                let dy = y as f32 - 32.0;
                let dz = z as f32 - 32.0;
                let r2 = dx * dx + dy * dy + dz * dz;
                if r2 <= 20.0 * 20.0 {
                    let bit = (z * 64 + y) * 64 + x;
                    mask[bit >> 5] |= 1u32 << (bit & 31);
                    let idx = ((z + 1) * 66 + (y + 1)) * 66 + (x + 1);
                    vox[idx] = if r2 <= 10.0 * 10.0 { 220 } else { 160 };
                }
            }
        }
    }
    let bnd = encode_masked_brick_u8(&vox, &mask, 3).unwrap();
    writer
        .write_encoded_brick(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 1,
                by: 0,
                bz: 0,
            },
            &bnd,
        )
        .unwrap();

    let mut hist = vec![0u64; 256];
    hist[160] = 25000;
    hist[220] = 4000;
    writer.finish(&[hist], false).unwrap();
    dest
}

#[test]
fn masked_void_and_boundary_render_cleanly_in_normal_and_inverted_modes() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_masked_void_and_boundary_pkg(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, manifest.intensity_type, 32 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let bg = [0.05, 0.12, 0.22];
    let target = OffscreenTarget::new(gpu, 128, 64, true).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(64.0, 32.0, 160.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Orthographic { half_height: 32.0 },
        viewport: [128, 64],
        near: 1.0,
        far: 500.0,
    };

    for (mode, invert) in [
        (RenderMode::Mip, false),
        (RenderMode::Mip, true),
        (RenderMode::Dvr, false),
        (RenderMode::Dvr, true),
        (RenderMode::Iso, false),
        (RenderMode::Iso, true),
    ] {
        let mut app = base_app([1.0, 1.0, 1.0], mode);
        app.invert = invert;
        app.window_low = 0.0;
        app.window_high = 255.0;
        app.iso_low = 185.0;
        app.iso_high = 240.0;
        app.dvr_density = 0.25;
        renderer.update_channels(gpu, &[app], manifest.intensity_type);

        let params = VolumeRenderParams {
            background_srgb: bg,
            filtering: Filtering::Trilinear,
            jitter_mode: JitterMode::Off,
            show_bounding_box: false,
            show_axes: false,
            ..Default::default()
        };
        renderer.render_volume(
            gpu,
            &VolumeRenderArgs {
                manifest,
                view: &view,
                lod: 0,
                channel_count: 1,
                params: &params,
                track_spheres: &[],
                extra_lines: &[],
                opaque_triangles: &[],
                slice_planes_3d: &[],
                hover: None,
            },
            &target,
        );
        let px = target.read_rgba8(gpu).unwrap();
        let bg_sample = &px[(32 * 128 + 20) * 4..((32 * 128 + 20) * 4 + 3)];
        let corner_sample = &px[(4 * 128 + 124) * 4..((4 * 128 + 124) * 4 + 3)];
        assert_eq!(
            bg_sample, corner_sample,
            "void brick region must match masked exterior background for {mode:?} invert={invert}"
        );
        assert!(
            bg_sample[0] < 80 && bg_sample[1] < 110,
            "masked region must not turn white when invert={invert} in {mode:?}: {bg_sample:?}"
        );

        let center_sample = &px[(32 * 128 + 96) * 4..((32 * 128 + 96) * 4 + 3)];
        assert_ne!(
            center_sample, bg_sample,
            "valid sphere must remain visible in {mode:?} invert={invert}"
        );
    }

    for (mode0, mode1) in [
        (RenderMode::Mip, RenderMode::Mip),
        (RenderMode::Dvr, RenderMode::Dvr),
        (RenderMode::Iso, RenderMode::Iso),
        (RenderMode::Mip, RenderMode::Dvr),
        (RenderMode::Dvr, RenderMode::Iso),
    ] {
        let mut a0 = base_app([1.0, 0.4, 0.2], mode0);
        a0.invert = true;
        a0.window_low = 0.0;
        a0.window_high = 255.0;
        a0.iso_low = 185.0;
        a0.iso_high = 240.0;
        a0.dvr_density = 0.25;
        let mut a1 = base_app([0.2, 0.8, 1.0], mode1);
        a1.invert = false;
        a1.window_low = 0.0;
        a1.window_high = 255.0;
        a1.iso_low = 185.0;
        a1.iso_high = 240.0;
        a1.dvr_density = 0.25;
        renderer.update_channels(gpu, &[a0, a1], manifest.intensity_type);
        let params = VolumeRenderParams {
            background_srgb: bg,
            filtering: Filtering::Trilinear,
            jitter_mode: JitterMode::Off,
            show_bounding_box: false,
            show_axes: false,
            ..Default::default()
        };
        renderer.render_volume(
            gpu,
            &VolumeRenderArgs {
                manifest,
                view: &view,
                lod: 0,
                channel_count: 2,
                params: &params,
                track_spheres: &[],
                extra_lines: &[],
                opaque_triangles: &[],
                slice_planes_3d: &[],
                hover: None,
            },
            &target,
        );
        let px = target.read_rgba8(gpu).unwrap();
        let bg_sample = &px[(32 * 128 + 20) * 4..((32 * 128 + 20) * 4 + 3)];
        let corner_sample = &px[(4 * 128 + 124) * 4..((4 * 128 + 124) * 4 + 3)];
        assert_eq!(
            bg_sample, corner_sample,
            "multi-channel void/masked must match background for ({mode0:?}, {mode1:?})"
        );
        assert!(
            bg_sample[0] < 80 && bg_sample[1] < 110,
            "multi-channel masked exterior must not turn white for ({mode0:?}, {mode1:?}): {bg_sample:?}"
        );
    }

    let slice_target = OffscreenTarget::new(gpu, 128, 64, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(DVec3::new(64.0, 32.0, 32.5), 32.0, [128, 64]);
    for invert in [false, true] {
        let mut app = base_app([1.0, 1.0, 1.0], RenderMode::Mip);
        app.invert = invert;
        app.window_low = 0.0;
        app.window_high = 255.0;
        renderer.update_channels(gpu, &[app], manifest.intensity_type);
        renderer.render_slice(
            gpu,
            &SliceRenderArgs {
                manifest,
                plane: &plane,
                lod: 0,
                channel_count: 1,
                filtering: Filtering::Trilinear,
                bg_srgb: bg,
            },
            &slice_target,
        );
        let px = slice_target.read_rgba8(gpu).unwrap();
        let void_px = &px[(32 * 128 + 20) * 4..((32 * 128 + 20) * 4 + 3)];
        let masked_px = &px[(4 * 128 + 120) * 4..((4 * 128 + 120) * 4 + 3)];
        let valid_px = &px[(32 * 128 + 96) * 4..((32 * 128 + 96) * 4 + 3)];
        assert_eq!(
            void_px, masked_px,
            "2D slice void and masked pixels must be seamless (invert={invert})"
        );
        assert!(
            void_px[0] < 80,
            "2D slice masked pixels must stay backdrop color (invert={invert}): {void_px:?}"
        );
        assert_ne!(valid_px, void_px);
    }

    let mut iso_app = base_app([1.0, 1.0, 1.0], RenderMode::Iso);
    iso_app.window_low = 0.0;
    iso_app.window_high = 255.0;
    iso_app.iso_low = 185.0;
    iso_app.iso_high = 240.0;
    let clip = ClipBounds::default();
    let pick_void = pick_volume_ray(&reader, &view, [20.0, 32.0], 0, 0, &clip, &[iso_app]);
    assert!(!pick_void.hit, "CPU pick must ignore void brick");

    let pick_valid = pick_volume_ray(&reader, &view, [96.0, 32.0], 0, 0, &clip, &[iso_app]);
    assert!(pick_valid.hit, "CPU pick must hit valid sphere");

    let spick_void = pick_slice_voxel(&reader, &plane, 20.0, 32.0, 0, &[iso_app]);
    assert!(
        spick_void.channel_values[0].is_nan(),
        "slice pick must report NaN on void brick"
    );
    let spick_masked = pick_slice_voxel(&reader, &plane, 120.0, 4.0, 0, &[iso_app]);
    assert!(
        spick_masked.channel_values[0].is_nan(),
        "slice pick must report NaN on masked boundary voxel"
    );
    let spick_valid = pick_slice_voxel(&reader, &plane, 96.0, 32.0, 0, &[iso_app]);
    assert!(spick_valid.hit && (spick_valid.raw_value - 220.0).abs() < 1e-3);
}

#[test]
fn iso_boundary_to_allvalid_brick_face_and_coarse_fallback_and_multich_slice() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let dest = dir.path().join("iso_seam.m4d");
    let dims = [128, 64, 64];
    let levels = compute_anisotropy_aware_levels(dims, Some([1.0, 1.0, 1.0]));
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "IsoSeam".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels,
        channels: vec![
            ChannelInfo {
                label: "Ch0".to_string(),
                source_type: "u8".to_string(),
                package_range: [0, 255],
                source_range: [0.0, 255.0],
                valid_observed_range: [100.0, 220.0],
            },
            ChannelInfo {
                label: "Ch1".to_string(),
                source_type: "u8".to_string(),
                package_range: [0, 255],
                source_range: [0.0, 255.0],
                valid_observed_range: [100.0, 220.0],
            },
        ],
        packaged_segmentations: vec![],
        shard_count: 0,
    };

    let mut writer = PackageWriter::create(&dest, manifest).unwrap();

    let mut mask0 = Box::new([0u32; BRICK_MASK_WORDS]);
    let mut vox0 = vec![100u8; BRICK_PAYLOAD_VOXELS];
    for z in 0..64usize {
        for y in 0..64usize {
            for x in 32..64usize {
                let bit = (z * 64 + y) * 64 + x;
                mask0[bit >> 5] |= 1u32 << (bit & 31);
                vox0[((z + 1) * 66 + (y + 1)) * 66 + (x + 1)] = 100;
            }
        }
    }
    let bnd0 = encode_masked_brick_u8(&vox0, &mask0, 3).unwrap();
    let solid220 = vec![220u8; BRICK_PAYLOAD_VOXELS];
    let void_payload = EncodedBrickPayload {
        kind: EncodedBrickKind::Void,
        bytes: None,
        min_val: 0,
        max_val: 0,
    };

    writer
        .write_encoded_brick(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &bnd0,
        )
        .unwrap();
    writer
        .write_brick_u8(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 1,
                by: 0,
                bz: 0,
            },
            &solid220,
        )
        .unwrap();
    writer
        .write_brick_u8(
            BrickKey {
                t: 0,
                c: 1,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &solid220,
        )
        .unwrap();
    writer
        .write_encoded_brick(
            BrickKey {
                t: 0,
                c: 1,
                lod: 0,
                bx: 1,
                by: 0,
                bz: 0,
            },
            &void_payload,
        )
        .unwrap();

    let mut coarse_mask = Box::new([0u32; BRICK_MASK_WORDS]);
    let mut coarse_vox = vec![180u8; BRICK_PAYLOAD_VOXELS];
    for z in 0..32usize {
        for y in 0..32usize {
            for x in 16..64usize {
                let bit = (z * 64 + y) * 64 + x;
                coarse_mask[bit >> 5] |= 1u32 << (bit & 31);
                coarse_vox[((z + 1) * 66 + (y + 1)) * 66 + (x + 1)] = 180;
            }
        }
    }
    let coarse_bnd = encode_masked_brick_u8(&coarse_vox, &coarse_mask, 3).unwrap();
    writer
        .write_encoded_brick(
            BrickKey {
                t: 0,
                c: 0,
                lod: 1,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &coarse_bnd,
        )
        .unwrap();

    let mut hist = vec![0u64; 256];
    hist[100] = 1000;
    hist[220] = 1000;
    writer.finish(&[hist.clone(), hist], false).unwrap();

    let reader = PackageReader::open(&dest).unwrap();
    let manifest = reader.manifest();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 32 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let bg = [0.05, 0.12, 0.22];
    let target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view_plus_x = CameraView {
        eye_world: DVec3::new(-120.0, 32.0, 32.0),
        orientation: DQuat::from_rotation_y(-std::f64::consts::FRAC_PI_2),
        projection: Projection::Orthographic { half_height: 24.0 },
        viewport: [64, 64],
        near: 1.0,
        far: 500.0,
    };

    let mut iso0 = base_app([1.0, 0.9, 0.8], RenderMode::Iso);
    iso0.window_low = 0.0;
    iso0.window_high = 255.0;
    iso0.iso_low = 180.0;
    iso0.iso_high = 180.0;
    let mut hidden_ch1 = base_app([0.0, 1.0, 0.0], RenderMode::Iso);
    hidden_ch1.visible = false;

    for filtering in [Filtering::Nearest, Filtering::Trilinear] {
        for ch_count in [1u32, 2u32] {
            if ch_count == 1 {
                renderer.update_channels(gpu, &[iso0], IntensityType::U8);
            } else {
                renderer.update_channels(gpu, &[iso0, hidden_ch1], IntensityType::U8);
            }
            let params = VolumeRenderParams {
                background_srgb: bg,
                filtering,
                jitter_mode: JitterMode::Off,
                show_bounding_box: false,
                show_axes: false,
                ..Default::default()
            };
            renderer.render_volume(
                gpu,
                &VolumeRenderArgs {
                    manifest,
                    view: &view_plus_x,
                    lod: 0,
                    channel_count: ch_count,
                    params: &params,
                    track_spheres: &[],
                    extra_lines: &[],
                    opaque_triangles: &[],
                    slice_planes_3d: &[],
                    hover: None,
                },
                &target,
            );
            let px = target.read_rgba8(gpu).unwrap();
            let center = &px[(32 * 64 + 32) * 4..((32 * 64 + 32) * 4 + 3)];
            assert!(
                center[0] > 60,
                "ISO ray crossing Boundary -> AllValid brick face must hit surface (ch={ch_count}, {filtering:?}): {center:?}"
            );
        }
    }

    let slice_target = OffscreenTarget::new(gpu, 128, 64, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(DVec3::new(64.0, 32.0, 32.5), 32.0, [128, 64]);
    let mut s0 = base_app([1.0, 0.0, 0.0], RenderMode::Mip);
    s0.window_low = 0.0;
    s0.window_high = 255.0;
    let mut s1 = base_app([0.0, 1.0, 0.0], RenderMode::Mip);
    s1.window_low = 0.0;
    s1.window_high = 255.0;
    renderer.update_channels(gpu, &[s0, s1], IntensityType::U8);
    renderer.render_slice(
        gpu,
        &SliceRenderArgs {
            manifest,
            plane: &plane,
            lod: 0,
            channel_count: 2,
            filtering: Filtering::Nearest,
            bg_srgb: bg,
        },
        &slice_target,
    );
    let spx = slice_target.read_rgba8(gpu).unwrap();
    let ch0_masked_ch1_valid = &spx[(32 * 128 + 10) * 4..((32 * 128 + 10) * 4 + 3)];
    assert!(
        ch0_masked_ch1_valid[1] > 180 && ch0_masked_ch1_valid[0] < 20,
        "2D slice where Ch0 is masked and Ch1 is valid must show Ch1 green: {ch0_masked_ch1_valid:?}"
    );

    let mut fallback_renderer =
        VolumeRenderer::new(gpu, IntensityType::U8, 32 * 1024 * 1024).unwrap();
    let k_coarse = BrickKey {
        t: 0,
        c: 0,
        lod: 1,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let rec_c = reader.lookup_brick(k_coarse).unwrap();
    let raw_c = reader.read_brick_raw_bytes(k_coarse).unwrap().unwrap();
    let slot_c = fallback_renderer
        .atlas_mut()
        .upload_brick(
            gpu,
            k_coarse,
            &raw_c.scalar,
            raw_c.valid_mask.as_deref(),
            rec_c.min_val,
            rec_c.max_val,
        )
        .unwrap();
    fallback_renderer.update_page_table(
        gpu,
        &[m4d_render::PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: m4d_render::PageTableEntry::pack_channel_lod(0, 1),
            page_slot: m4d_render::PageTableEntry::pack_page_slot(slot_c.page, slot_c.local_slot),
            min_max: m4d_render::PageTableEntry::pack_min_max(rec_c.min_val, rec_c.max_val),
            flags: m4d_render::ENTRY_RESIDENT_MASKED,
            _pad: 0,
        }],
    );
    let mut mip_inv = base_app([1.0, 1.0, 1.0], RenderMode::Mip);
    mip_inv.invert = true;
    mip_inv.window_low = 0.0;
    mip_inv.window_high = 255.0;
    fallback_renderer.update_channels(gpu, &[mip_inv], IntensityType::U8);
    let fb_target = OffscreenTarget::new(gpu, 128, 64, true).unwrap();
    let view_z = CameraView {
        eye_world: DVec3::new(64.0, 32.0, 160.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Orthographic { half_height: 32.0 },
        viewport: [128, 64],
        near: 1.0,
        far: 500.0,
    };
    let fb_params = VolumeRenderParams {
        background_srgb: bg,
        filtering: Filtering::Trilinear,
        jitter_mode: JitterMode::Off,
        show_bounding_box: false,
        show_axes: false,
        ..Default::default()
    };
    fallback_renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view_z,
            lod: 0,
            channel_count: 1,
            params: &fb_params,
            track_spheres: &[],
            extra_lines: &[],
            opaque_triangles: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &fb_target,
    );
    let fb_px = fb_target.read_rgba8(gpu).unwrap();
    let left_masked = &fb_px[(32 * 128 + 10) * 4..((32 * 128 + 10) * 4 + 3)];
    let right_valid = &fb_px[(32 * 128 + 96) * 4..((32 * 128 + 96) * 4 + 3)];
    assert!(
        left_masked[0] < 80 && left_masked[1] < 110,
        "coarse-LOD fallback masked left side must stay backdrop color: {left_masked:?}"
    );
    assert_ne!(
        right_valid, left_masked,
        "coarse-LOD fallback valid right side must render"
    );
}

#[test]
fn mask_pool_grows_and_reclaims_slots_across_eviction_and_resize() {
    let gpu = shared_gpu();
    let mut atlas = ScalarAtlas::new(gpu, IntensityType::U8, 64 * 1024 * 1024).unwrap();
    let scalar = vec![128u8; BRICK_PAYLOAD_VOXELS];
    let mask = vec![0xAAAA_AAAAu32; BRICK_MASK_WORDS];
    let initial_gen = atlas.generation();

    for i in 0..72u32 {
        let key = BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: i,
            by: 0,
            bz: 0,
        };
        let slot = atlas
            .upload_brick(gpu, key, &scalar, Some(&mask), 100, 200)
            .unwrap();
        assert!(slot.mask_slot.is_some());
    }
    assert_eq!(atlas.resident_count(), 72);
    assert!(
        atlas.generation() > initial_gen,
        "growing mask pool beyond initial 64 slots must bump atlas generation"
    );

    atlas.resize_budget(gpu, 2 * 1024 * 1024).unwrap();
    let cap = atlas.layout().slots_per_page as usize * atlas.layout().max_pages;
    assert!(atlas.resident_count() <= cap);

    for i in 100..(100 + cap as u32 + 4) {
        let key = BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx: i,
            by: 0,
            bz: 0,
        };
        let s = atlas
            .upload_brick(gpu, key, &scalar, Some(&mask), 100, 200)
            .unwrap();
        assert!(s.mask_slot.is_some());
    }
    assert!(atlas.resident_count() <= cap);
    atlas.clear(gpu);
    assert_eq!(atlas.resident_count(), 0);
}
