use crate::shader_hardening::{default_view, simple_manifest};
use crate::{shared_gpu, upload_l0_bricks};
use glam::DVec3;
use m4d_format::{BRICK_CORE_DIM, BrickKey, IntensityType, LevelInfo, PackageReader};
use m4d_render::{
    ChannelAppearance, ClipBounds, Colormap, ENTRY_CONSTANT, Filtering, GpuPageTable,
    MAX_LOD_LEVELS, OffscreenTarget, PageTableEntry, RenderError, RenderMode, ScalarAtlas,
    SlicePlane, SliceRenderArgs, VolumePickQuery, VolumeRenderArgs, VolumeRenderParams,
    VolumeRenderer, brick_hash, linear_to_srgb, pick_volume_ray_cached, read_staging_buffer,
};
use m4d_testkit::packages::build_sphere_pkg;
use tempfile::tempdir;

#[test]
fn readback_error_paths_do_not_panic_not_mapped_and_keep_device_usable() {
    let gpu = shared_gpu();

    let destroyed_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("destroyed-staging"),
        size: 64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    destroyed_buf.destroy();
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let err = read_staging_buffer(gpu, &destroyed_buf, 64);
    assert!(
        matches!(err, Err(RenderError::Readback(_))),
        "destroyed MAP_READ buffer must return Readback error, got {err:?}"
    );
    if let Some(val_err) = pollster::block_on(scope.pop()) {
        assert!(
            !val_err.to_string().to_lowercase().contains("not mapped"),
            "readback error path must not emit NotMapped validation error: {val_err}"
        );
    }

    let small_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("small-staging"),
        size: 16,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let oob_err = read_staging_buffer(gpu, &small_buf, 32);
    assert!(matches!(oob_err, Err(RenderError::Readback(_))));

    let unaligned_err = read_staging_buffer(gpu, &small_buf, 3);
    assert!(matches!(unaligned_err, Err(RenderError::Readback(_))));
    let empty_ok = read_staging_buffer(gpu, &small_buf, 0).unwrap();
    assert!(empty_ok.is_empty());

    let src = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("valid-src"),
        size: 16,
        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let payload: [u8; 16] = [11, 22, 33, 44, 5, 6, 7, 8, 9, 10, 1, 2, 3, 4, 15, 16];
    gpu.queue.write_buffer(&src, 0, &payload);
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("valid-readback-copy"),
        });
    enc.copy_buffer_to_buffer(&src, 0, &small_buf, 0, 16);
    gpu.queue.submit(Some(enc.finish()));
    let got = read_staging_buffer(gpu, &small_buf, 16).unwrap();
    assert_eq!(got, payload);
}

#[test]
fn manifest_with_over_max_lod_levels_clamps_safely_in_slice_volume_and_picking() {
    let gpu = shared_gpu();
    let levels: Vec<LevelInfo> = (0..(MAX_LOD_LEVELS + 2))
        .map(|i| {
            let s = 1u32 << i;
            let d = (16384u32 / s).max(1);
            LevelInfo {
                dimensions_xyz: [d, d, 64],
                scale_xyz: [s, s, 1],
            }
        })
        .collect();
    let manifest = simple_manifest(
        [16384, 16384, 64],
        [1.0, 1.0, 1.0],
        IntensityType::U8,
        1,
        levels,
    );
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 32 * 1024 * 1024).unwrap();
    let app = ChannelAppearance {
        colormap: Colormap::Grayscale,
        ..ChannelAppearance::default_for_channel(0, 0.0, 255.0)
    };
    renderer.update_channels(gpu, &[app], IntensityType::U8);
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: PageTableEntry::pack_channel_lod(0, (MAX_LOD_LEVELS - 1) as u32),
            page_slot: 0,
            min_max: PageTableEntry::pack_min_max(200, 200),
            flags: ENTRY_CONSTANT,
            _pad: 0,
        }],
    );
    renderer
        .label_atlas_mut()
        .set_display_lods(Some(13), Some(13));
    renderer.label_atlas_mut().set_display(true, 0, 0.5);

    let slice_t = OffscreenTarget::new(gpu, 32, 32, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 32.0), 32.0, [32, 32]);
    renderer.render_slice(
        gpu,
        &SliceRenderArgs {
            manifest: &manifest,
            plane: &plane,
            lod: 13,
            channel_count: 1,
            filtering: Filtering::Nearest,
            bg_srgb: [0.0, 0.0, 0.0],
        },
        &slice_t,
    );
    let spx = slice_t.read_rgba8(gpu).unwrap();
    let exp = (linear_to_srgb(200.0 / 255.0) * 255.0).round() as u8;
    assert!(spx[(16 * 32 + 16) * 4].abs_diff(exp) <= 2);

    let vol_t = OffscreenTarget::new(gpu, 32, 32, true).unwrap();
    let view = default_view(DVec3::new(32.0, 32.0, 200.0), [32, 32]);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &view,
            lod: 13,
            channel_count: 1,
            params: &VolumeRenderParams::default(),
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );

    let pick = pick_volume_ray_cached(
        &manifest,
        &VolumePickQuery {
            view: &view,
            pixel: [16.0, 16.0],
            timepoint: 0,
            lod: 13,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: None,
            appearances: &[app],
            pick_labels: false,
            section_planes: &[],
        },
        |_, _, _, _| None,
        |_| 0,
    );
    assert!(!pick.hit);
}

#[test]
fn page_table_deduplicates_and_doubles_past_64_collisions_on_gpu() {
    let gpu = shared_gpu();

    let mut pt = GpuPageTable::new(gpu, 256);
    let dups: Vec<PageTableEntry> = (1..=100u16)
        .map(|v| PageTableEntry {
            bx: 1,
            by: 2,
            bz: 3,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: 0,
            min_max: PageTableEntry::pack_min_max(v, v),
            flags: ENTRY_CONSTANT,
            _pad: 0,
        })
        .collect();
    pt.rebuild(gpu, &dups);
    assert_eq!(pt.capacity(), 256);
    assert_eq!(pt.max_probes(), 1);
    assert_eq!(
        pt.lookup_cpu(1, 2, 3, 0, 0).unwrap().min_max,
        PageTableEntry::pack_min_max(100, 100)
    );

    let mut colliding = Vec::with_capacity(70);
    let mut bx = 0u32;
    while colliding.len() < 70 {
        if brick_hash(bx, 0, 0, 0) & 255 == 0 {
            colliding.push(PageTableEntry {
                bx,
                by: 0,
                bz: 0,
                channel_lod: 0,
                page_slot: 0,
                min_max: PageTableEntry::pack_min_max(200, 200),
                flags: ENTRY_CONSTANT,
                _pad: 0,
            });
        }
        bx += 1;
    }
    let last_bx = colliding.last().unwrap().bx;
    let width = (last_bx + 1) * BRICK_CORE_DIM;
    let manifest = simple_manifest(
        [width, 64, 64],
        [1.0, 1.0, 1.0],
        IntensityType::U8,
        1,
        vec![LevelInfo {
            dimensions_xyz: [width, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
    );
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 32 * 1024 * 1024).unwrap();
    renderer.update_page_table(gpu, &colliding);
    assert!(renderer.page_table().capacity() >= 512);
    assert!(renderer.page_table().max_probes() <= 64);
    for e in &colliding {
        assert_eq!(
            renderer.page_table().lookup_cpu(e.bx, 0, 0, 0, 0),
            Some(*e),
            "missing colliding entry bx={}",
            e.bx
        );
    }

    let app = ChannelAppearance {
        colormap: Colormap::Grayscale,
        ..ChannelAppearance::default_for_channel(0, 0.0, 255.0)
    };
    renderer.update_channels(gpu, &[app], IntensityType::U8);
    let target = OffscreenTarget::new(gpu, 16, 16, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(
        DVec3::new(f64::from(last_bx * 64 + 32), 32.0, 32.0),
        8.0,
        [16, 16],
    );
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
        &target,
    );
    let px = target.read_rgba8(gpu).unwrap();
    let exp = (linear_to_srgb(200.0 / 255.0) * 255.0).round() as u8;
    let c = (8 * 16 + 8) * 4;
    assert!(
        px[c].abs_diff(exp) <= 2,
        "70th colliding brick must render constant ~{exp}, got {}",
        px[c]
    );

    let vol_t = OffscreenTarget::new(gpu, 16, 16, true).unwrap();
    let vol_view = m4d_render::CameraView {
        eye_world: DVec3::new(f64::from(last_bx * 64 + 32), 32.0, 200.0),
        orientation: glam::DQuat::IDENTITY,
        projection: m4d_render::Projection::Orthographic { half_height: 8.0 },
        viewport: [16, 16],
        near: 1.0,
        far: 500.0,
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &vol_view,
            lod: 0,
            channel_count: 1,
            params: &VolumeRenderParams {
                show_bounding_box: false,
                show_axes: false,
                filtering: Filtering::Nearest,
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
    let vpx = vol_t.read_rgba8(gpu).unwrap();
    assert!(
        vpx[c].abs_diff(exp) <= 2,
        "3D volume 70th colliding brick must render constant ~{exp}, got {}",
        vpx[c]
    );
}

#[test]
fn scalar_atlas_deferred_lru_restores_front_order() {
    let gpu = shared_gpu();
    let payload_len = IntensityType::U8.payload_bytes();
    let mut atlas = ScalarAtlas::new(gpu, IntensityType::U8, payload_len as u64 * 4).unwrap();
    let cap = atlas.layout().capacity();
    assert!(cap >= 3, "expected atlas capacity >= 3, got {cap}");

    let data = vec![7u8; payload_len];
    let key = |bx: u32| BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx,
        by: 0,
        bz: 0,
    };

    for bx in 0..cap as u32 {
        atlas.upload_brick(gpu, key(bx), &data, None, 7, 7).unwrap();
    }
    atlas.set_pinned([key(0)]);
    for bx in 1..cap as u32 {
        atlas.touch(key(bx));
    }

    atlas
        .upload_brick(gpu, key(cap as u32), &data, None, 7, 7)
        .unwrap();
    assert!(atlas.get(key(0)).is_some());
    assert!(atlas.get(key(1)).is_none());
    assert!(atlas.get(key(2)).is_some());
    assert!(atlas.get(key(cap as u32)).is_some());

    atlas.set_pinned([]);
    atlas
        .upload_brick(gpu, key(cap as u32 + 1), &data, None, 7, 7)
        .unwrap();
    assert!(
        atlas.get(key(0)).is_none(),
        "deferred pinned brick K0 must stay at LRU front and be evicted next"
    );
    assert!(
        atlas.get(key(2)).is_some(),
        "newer brick K2 must remain resident when K0 is evicted"
    );
}

#[test]
fn volume_picking_matches_gpu_for_inverted_iso_front_section_planes_and_16ch_cap() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let (pkg, raw_brick) = build_sphere_pkg(
        dir.path(),
        "pick_parity",
        DVec3::splat(32.0),
        18.0,
        50000,
        false,
    );
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let inv_iso = ChannelAppearance {
        mode: RenderMode::Iso,
        color: [1.0, 0.5, 0.2],
        iso_low: 55000.0,
        iso_high: 20000.0,
        ..ChannelAppearance::default_for_channel(0, 0.0, 65535.0)
    };
    renderer.update_channels(gpu, &[inv_iso], IntensityType::U16);
    let target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view = default_view(DVec3::new(32.0, 32.0, 120.0), [64, 64]);
    let params = VolumeRenderParams {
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
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let iso_px = target.read_rgba8(gpu).unwrap();
    let c = (32 * 64 + 32) * 4;
    assert!(
        iso_px[c] < 10 && iso_px[c + 1] < 10 && iso_px[c + 2] < 10,
        "inverted iso_low=55000/iso_high=20000 must clamp hi=55000 and miss 50000 sphere: {:?}",
        &iso_px[c..c + 4]
    );
    let iso_pick = pick_volume_ray_cached(
        manifest,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Trilinear,
            clip: &ClipBounds::default(),
            clip_plane: None,
            appearances: &[inv_iso],
            pick_labels: false,
            section_planes: &[],
        },
        |_t, _c, _l, xyz| {
            let idx =
                ((xyz[2] + 1) as usize * 66 + (xyz[1] + 1) as usize) * 66 + (xyz[0] + 1) as usize;
            Some(f32::from(raw_brick[idx]))
        },
        |_| 0,
    );
    assert!(!iso_pick.hit);

    let mip_app = ChannelAppearance::default_for_channel(0, 0.0, 65535.0);
    let front_plane = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 64.0), 32.0, [64, 64]);
    let front_pick = pick_volume_ray_cached(
        manifest,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: None,
            appearances: &[mip_app],
            pick_labels: false,
            section_planes: &[front_plane],
        },
        |_, _, _, _| None,
        |_| 0,
    );
    assert!(
        front_pick.hit
            && (front_pick.world_pos.z - 64.0).abs() < 1e-3
            && front_pick.channel_values.len() == 1
    );

    let mid_plane = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 60.0), 32.0, [64, 64]);
    let clipped_pick = pick_volume_ray_cached(
        manifest,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: Some([0.0, 0.0, -1.0, 32.0]),
            appearances: &[mip_app],
            pick_labels: false,
            section_planes: &[mid_plane],
        },
        |_, _, _, _| None,
        |_| 0,
    );
    assert!(clipped_pick.hit && (clipped_pick.world_pos.z - 60.0).abs() < 1e-3);

    let parallel_clipped_pick = pick_volume_ray_cached(
        manifest,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: Some([1.0, 0.0, 0.0, -100.0]),
            appearances: &[mip_app],
            pick_labels: false,
            section_planes: &[mid_plane],
        },
        |_, _, _, _| None,
        |_| 0,
    );
    assert!(parallel_clipped_pick.hit && (parallel_clipped_pick.world_pos.z - 60.0).abs() < 1e-3);

    let manifest_18 = simple_manifest(
        [64, 64, 64],
        [1.0, 1.0, 1.0],
        IntensityType::U16,
        18,
        vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
    );
    let apps_18: Vec<ChannelAppearance> = (0..18)
        .map(|i| ChannelAppearance {
            visible: i >= 16,
            mode: if i == 16 {
                RenderMode::Iso
            } else {
                RenderMode::Mip
            },
            ..ChannelAppearance::default_for_channel(i, 0.0, 65535.0)
        })
        .collect();
    let pick_hi_only = pick_volume_ray_cached(
        &manifest_18,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: None,
            appearances: &apps_18,
            pick_labels: false,
            section_planes: &[],
        },
        |_t, ch, _l, _xyz| if ch >= 16 { Some(50000.0) } else { None },
        |_| 0,
    );
    assert!(pick_hi_only.hit);
    assert_eq!(pick_hi_only.winning_channel, 16);
    assert_eq!(pick_hi_only.channel_values.len(), 18);

    let mut r18 = VolumeRenderer::new(gpu, IntensityType::U16, 32 * 1024 * 1024).unwrap();
    r18.update_page_table(
        gpu,
        &[
            PageTableEntry {
                bx: 0,
                by: 0,
                bz: 0,
                channel_lod: PageTableEntry::pack_channel_lod(16, 0),
                page_slot: 0,
                min_max: PageTableEntry::pack_min_max(50000, 50000),
                flags: ENTRY_CONSTANT,
                _pad: 0,
            },
            PageTableEntry {
                bx: 0,
                by: 0,
                bz: 0,
                channel_lod: PageTableEntry::pack_channel_lod(17, 0),
                page_slot: 0,
                min_max: PageTableEntry::pack_min_max(50000, 50000),
                flags: ENTRY_CONSTANT,
                _pad: 0,
            },
        ],
    );
    r18.update_channels(gpu, &apps_18, IntensityType::U16);
    r18.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest_18,
            view: &view,
            lod: 0,
            channel_count: 18,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px18 = target.read_rgba8(gpu).unwrap();
    assert!(
        px18[c] > 20 || px18[c + 1] > 20 || px18[c + 2] > 20,
        "channels 16..18 visible alone must render in 3D via visible packing, got {:?}",
        &px18[c..c + 3]
    );

    let mut only_ch17 = apps_18.clone();
    only_ch17[16].visible = false;
    only_ch17[17].color = [0.0, 1.0, 0.0];
    r18.update_channels(gpu, &only_ch17, IntensityType::U16);
    r18.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest_18,
            view: &view,
            lod: 0,
            channel_count: 18,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px17 = target.read_rgba8(gpu).unwrap();
    assert!(
        px17[c + 1] > 120 && px17[c] < 10 && px17[c + 2] < 10,
        "single visible channel 17 must render in 3D via VolumeChTier::One, got {:?}",
        &px17[c..c + 3]
    );

    let mut all_18_visible: Vec<ChannelAppearance> = (0..18)
        .map(|i| ChannelAppearance {
            visible: true,
            mode: RenderMode::Mip,
            color: if i == 17 {
                [0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0]
            },
            ..ChannelAppearance::default_for_channel(i, 0.0, 65535.0)
        })
        .collect();
    r18.update_channels(gpu, &all_18_visible, IntensityType::U16);
    r18.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest_18,
            view: &view,
            lod: 0,
            channel_count: 18,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px_all18_3d = target.read_rgba8(gpu).unwrap();
    assert_eq!(
        &px_all18_3d[c..c + 3],
        &[0, 0, 0],
        "when 18 channels are simultaneously visible, 3D clamps to first 16 visible slots"
    );

    let slice_target = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let plane = m4d_render::SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 32.5), 32.0, [64, 64]);
    r18.render_slice(
        gpu,
        &m4d_render::SliceRenderArgs {
            manifest: &manifest_18,
            plane: &plane,
            lod: 0,
            channel_count: 18,
            filtering: Filtering::Nearest,
            bg_srgb: [0.0, 0.0, 0.0],
        },
        &slice_target,
    );
    let px_all18_2d = slice_target.read_rgba8(gpu).unwrap();
    assert!(
        px_all18_2d[c + 2] > 120,
        "2D slice must render all 18 simultaneously visible channels including ch17, got {:?}",
        &px_all18_2d[c..c + 3]
    );

    all_18_visible[0].visible = true;
    let pick_all18 = pick_volume_ray_cached(
        &manifest_18,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: None,
            appearances: &all_18_visible,
            pick_labels: false,
            section_planes: &[],
        },
        |_t, ch, _l, _xyz| {
            if ch == 0 {
                Some(40000.0)
            } else if ch >= 16 {
                Some(50000.0)
            } else {
                None
            }
        },
        |_| 0,
    );
    assert!(pick_all18.hit);
    assert_eq!(pick_all18.winning_channel, 0);
    assert_eq!(pick_all18.channel_values.len(), 18);
}
