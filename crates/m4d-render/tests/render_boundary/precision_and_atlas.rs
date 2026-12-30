use crate::pipelines::base_app;
use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageReader, PhysicalUnit,
};
use m4d_render::{
    AtlasLayout, CameraView, ChannelAppearance, Colormap, ENTRY_CONSTANT, ENTRY_RESIDENT,
    Filtering, GpuPageTable, JitterMode, OffscreenTarget, PageTableEntry, Projection, RenderMode,
    ScalarAtlas, SlicePlane, SlicePlane3d, SliceRenderArgs, TrackSphereInstance, VolumeRenderArgs,
    VolumeRenderParams, VolumeRenderer, compute_scale_bar, linear_to_srgb,
};
use m4d_testkit::packages::build_brick_seam_ramp_pkg;
use tempfile::tempdir;
use uuid::Uuid;

#[test]
fn budget_scaled_atlas_upload_and_high_coordinate_page_table_lookup() {
    let gpu = shared_gpu();
    let mut atlas = ScalarAtlas::new(gpu, IntensityType::U16, 128 * 1024 * 1024).unwrap();
    let total_slots = atlas.layout().slots_per_page as usize * atlas.layout().max_pages;
    assert!(atlas.layout().slots_per_page >= 64);
    assert!(total_slots as u64 * (BRICK_PAYLOAD_VOXELS as u64 * 2) <= 128 * 1024 * 1024);

    let cell_layout = AtlasLayout::choose(
        IntensityType::U8,
        4 * 1024 * 1024 * 1024,
        gpu.capabilities.max_texture_dimension_3d,
        gpu.capabilities.supports_r16_unorm,
    );
    let cell_slots = cell_layout.slots_per_page as usize * cell_layout.max_pages;
    assert!(
        cell_slots >= 13_500,
        "4 GiB U8 atlas must fit >=13500 slots, got {cell_slots}"
    );

    let mut brick_bytes = vec![0u8; BRICK_PAYLOAD_VOXELS * 2];
    brick_bytes[0..2].copy_from_slice(&1234u16.to_le_bytes());

    let k0 = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 50000,
        by: 40000,
        bz: 30000,
    };
    let s0 = atlas
        .upload_brick(gpu, k0, &brick_bytes, None, 0, 1234)
        .unwrap();
    assert_eq!(atlas.allocated_pages(), 1);
    assert_eq!(atlas.resident_count(), 1);
    assert_eq!(s0.page, 0);
    assert_eq!(s0.local_slot, 0);

    let mut pt = GpuPageTable::new(gpu, 256);
    pt.rebuild(
        gpu,
        &[
            PageTableEntry {
                bx: k0.bx,
                by: k0.by,
                bz: k0.bz,
                channel_lod: PageTableEntry::pack_channel_lod(k0.c, k0.lod),
                page_slot: PageTableEntry::pack_page_slot(s0.page, s0.local_slot),
                min_max: PageTableEntry::pack_min_max(0, 1234),
                flags: ENTRY_RESIDENT,
                _pad: 0,
            },
            PageTableEntry {
                bx: 50001,
                by: 40000,
                bz: 30000,
                channel_lod: PageTableEntry::pack_channel_lod(0, 0),
                page_slot: 0,
                min_max: PageTableEntry::pack_min_max(77, 77),
                flags: ENTRY_CONSTANT,
                _pad: 0,
            },
        ],
    );

    let found_res = pt.lookup_cpu(50000, 40000, 30000, 0, 0).unwrap();
    assert_eq!(found_res.flags, ENTRY_RESIDENT);
    assert_eq!(found_res.min_max, PageTableEntry::pack_min_max(0, 1234));

    let found_const = pt.lookup_cpu(50001, 40000, 30000, 0, 0).unwrap();
    assert_eq!(found_const.flags, ENTRY_CONSTANT);
    assert_eq!(found_const.min_max & 0xFFFF, 77);

    assert!(pt.lookup_cpu(50002, 40000, 30000, 0, 0).is_none());
}

#[test]
fn brick_seam_trilinear_halo_continuity_across_x63_64() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_brick_seam_ramp_pkg(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);
    renderer.update_channels(
        gpu,
        &[ChannelAppearance {
            colormap: Colormap::Grayscale,
            ..base_app([1.0, 1.0, 1.0], RenderMode::Mip)
        }],
        IntensityType::U16,
    );

    let target = OffscreenTarget::new(gpu, 128, 64, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(DVec3::new(64.0, 32.0, 32.5), 32.0, [128, 64]);
    renderer.render_slice(
        gpu,
        &SliceRenderArgs {
            manifest,
            plane: &plane,
            lod: 0,
            channel_count: 1,
            filtering: Filtering::Trilinear,
            bg_srgb: [0.0, 0.0, 0.0],
        },
        &target,
    );
    let px = target.read_rgba8(gpu).unwrap();
    let row_y = 32usize;
    for x in 58..70usize {
        let cur = px[(row_y * 128 + x) * 4];
        let next = px[(row_y * 128 + x + 1) * 4];
        assert!(
            next >= cur && next.saturating_sub(cur) <= 4,
            "trilinear discontinuity at brick seam x={x}->{}: {cur}->{next}",
            x + 1
        );
    }
}

#[test]
fn camera_relative_50k_precision_coarse_lod_fallback_and_scale_bar() {
    let gpu = shared_gpu();
    let big_manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Giant50K".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [60000, 60000, 60000],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [60000, 60000, 60000],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 64 * 1024 * 1024).unwrap();
    let b = 50000u32 / 64;
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: b,
            by: b,
            bz: b,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: 0,
            min_max: PageTableEntry::pack_min_max(200, 200),
            flags: ENTRY_CONSTANT,
            _pad: 0,
        }],
    );
    let app = ChannelAppearance {
        colormap: Colormap::Grayscale,
        window_high: 255.0,
        ..base_app([1.0, 1.0, 1.0], RenderMode::Mip)
    };
    renderer.update_channels(gpu, &[app], IntensityType::U8);

    let target = OffscreenTarget::new(gpu, 32, 32, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(DVec3::new(50000.5, 50000.5, 50000.5), 8.0, [32, 32]);
    renderer.render_slice(
        gpu,
        &SliceRenderArgs {
            manifest: &big_manifest,
            plane: &plane,
            lod: 0,
            channel_count: 1,
            filtering: Filtering::Nearest,
            bg_srgb: [0.0, 0.0, 0.0],
        },
        &target,
    );
    let px = target.read_rgba8(gpu).unwrap();
    let exp = (linear_to_srgb(200.0 / 255.0) * 255.0).round() as u8;
    assert!(px[(16 * 32 + 16) * 4].abs_diff(exp) <= 2);

    let bar = compute_scale_bar(0.003, 400, Some(PhysicalUnit::Micrometer)).unwrap();
    assert!(!bar.label.contains("000000") && bar.label.ends_with("nm"));

    let fallback_manifest = Manifest {
        dimensions_xyz: [128, 128, 128],
        levels: vec![
            LevelInfo {
                dimensions_xyz: [128, 128, 128],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [2, 2, 2],
            },
        ],
        ..big_manifest
    };
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: PageTableEntry::pack_channel_lod(0, 1),
            page_slot: 0,
            min_max: PageTableEntry::pack_min_max(180, 180),
            flags: ENTRY_CONSTANT,
            _pad: 0,
        }],
    );
    let exp_fb = (linear_to_srgb(180.0 / 255.0) * 255.0).round() as u8;
    let slice_t = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let fb_plane = SlicePlane::orthogonal_xy(DVec3::new(64.0, 64.0, 64.0), 64.0, [64, 64]);
    renderer.render_slice(
        gpu,
        &SliceRenderArgs {
            manifest: &fallback_manifest,
            plane: &fb_plane,
            lod: 0,
            channel_count: 1,
            filtering: Filtering::Nearest,
            bg_srgb: [0.0, 0.0, 0.0],
        },
        &slice_t,
    );
    let c = (32 * 64 + 32) * 4;
    assert!(slice_t.read_rgba8(gpu).unwrap()[c].abs_diff(exp_fb) <= 2);

    let vol_t = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(64.0, 64.0, -160.0),
        orientation: DQuat::from_rotation_y(std::f64::consts::PI),
        projection: Projection::Orthographic { half_height: 80.0 },
        viewport: [64, 64],
        near: 1.0,
        far: 500.0,
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &fallback_manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &VolumeRenderParams {
                show_bounding_box: false,
                show_axes: false,
                filtering: Filtering::Nearest,
                jitter_mode: JitterMode::Off,
                ..Default::default()
            },
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    assert!(vol_t.read_rgba8(gpu).unwrap()[c].abs_diff(exp_fb) <= 2);
}

#[test]
fn categorical_labels_tracks_and_3d_slice_planes_depth_occlusion() {
    let gpu = shared_gpu();
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "AnnGpu".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: [64, 64, 64],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U8,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Bg".to_string(),
            source_type: "u8".to_string(),
            package_range: [0, 255],
            source_range: [0.0, 255.0],
            valid_observed_range: [0.0, 255.0],
        }],
        shard_count: 1,
        packaged_segmentations: Vec::new(),
    };
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 64 * 1024 * 1024).unwrap();
    renderer.update_channels(
        gpu,
        &[ChannelAppearance::default_for_channel(0, 0.0, 255.0)],
        IntensityType::U8,
    );
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: 0,
            min_max: PageTableEntry::pack_min_max(0, 0),
            flags: ENTRY_CONSTANT,
            _pad: 0,
        }],
    );

    let mut label_chunk = vec![0u16; 64 * 64 * 64];
    for z in 24..40 {
        for y in 24..40 {
            for x in 24..40 {
                label_chunk[(z * 64 + y) * 64 + x] = 7;
            }
        }
    }
    renderer
        .label_atlas_mut()
        .upload_chunk(
            gpu,
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &label_chunk,
        )
        .unwrap();
    renderer
        .label_atlas_mut()
        .update_palette(gpu, &[(7, [1.0, 0.0, 0.0], true)]);
    renderer.label_atlas_mut().rebuild_page_table(gpu, 0, 0);
    renderer.label_atlas_mut().set_display(true, 0, 0.8);

    let slice_t = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 32.0), 32.0, [64, 64]);
    renderer.render_slice(
        gpu,
        &SliceRenderArgs {
            manifest: &manifest,
            plane: &plane,
            lod: 0,
            channel_count: 1,
            filtering: Filtering::Nearest,
            bg_srgb: [0.0, 0.0, 0.0],
        },
        &slice_t,
    );
    let spx = slice_t.read_rgba8(gpu).unwrap();
    let center = (32 * 64 + 32) * 4;
    assert!(spx[center] > 210 && spx[center + 1] < 10 && spx[(4 * 64 + 4) * 4] < 10);

    let vol_t = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(32.0, 32.0, -40.0),
        orientation: DQuat::from_rotation_y(std::f64::consts::PI),
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport: [64, 64],
        near: 1.0,
        far: 300.0,
    };
    let vol_params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Nearest,
        ..Default::default()
    };
    let behind_sphere = TrackSphereInstance {
        center_world: DVec3::new(32.0, 32.0, 52.0),
        radius_world: 10.0,
        color_srgb: [0.0, 1.0, 0.0],
        pick_id: 1,
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[behind_sphere],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    let px_behind = vol_t.read_rgba8(gpu).unwrap();
    assert!(px_behind[center] > 170 && px_behind[center + 1].abs_diff(px_behind[center + 2]) <= 1);

    let front_sphere = TrackSphereInstance {
        center_world: DVec3::new(32.0, 32.0, 10.0),
        radius_world: 8.0,
        color_srgb: [0.0, 0.0, 1.0],
        pick_id: 2,
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[front_sphere],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    let px_front = vol_target_read(&vol_t, gpu);
    assert!(px_front[center + 2] > 150 && px_front[center] < 20);

    let slice_in_3d = SlicePlane3d {
        plane: SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 15.0), 32.0, [64, 64]),
        texture_view: slice_t.color_view(),
        texture_id: slice_t.unique_id(),
    };
    renderer.label_atlas_mut().set_display(false, 0, 0.0);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[behind_sphere],
            slice_planes_3d: &[slice_in_3d],
            hover: None,
        },
        &vol_t,
    );
    let px_s3d = vol_t.read_rgba8(gpu).unwrap();
    assert!(px_s3d[center] > 180 && px_s3d[center + 1] < 20);
}

fn vol_target_read(t: &OffscreenTarget, gpu: &m4d_render::GpuContext) -> Vec<u8> {
    t.read_rgba8(gpu).unwrap()
}

#[test]
fn scalar_atlas_pinned_eviction_bumps_generation() {
    let gpu = shared_gpu();
    let payload_len = IntensityType::U8.payload_bytes();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, payload_len as u64 * 2).unwrap();
    let cap = renderer.atlas().layout().capacity();
    assert!((1..=8).contains(&cap));

    let data = vec![42u8; payload_len];
    let mut keys = Vec::new();
    for bx in 0..cap as u32 {
        let key = BrickKey {
            t: 0,
            c: 0,
            lod: 0,
            bx,
            by: 0,
            bz: 0,
        };
        renderer
            .atlas_mut()
            .upload_brick(gpu, key, &data, None, 42, 42)
            .unwrap();
        keys.push(key);
    }
    renderer.atlas_mut().set_pinned(keys.iter().copied());
    let gen_before = renderer.atlas().generation();

    let overflow_key = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: cap as u32 + 1,
        by: 0,
        bz: 0,
    };
    renderer
        .atlas_mut()
        .upload_brick(gpu, overflow_key, &data, None, 42, 42)
        .unwrap();
    assert!(renderer.atlas().generation() > gen_before);
    assert!(renderer.atlas().get(overflow_key).is_some());
    assert!(keys.iter().any(|&k| renderer.atlas().get(k).is_none()));
}
