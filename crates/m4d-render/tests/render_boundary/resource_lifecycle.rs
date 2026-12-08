use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_MASK_WORDS, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo,
    FORMAT_VERSION, IntensityType, LevelInfo, Manifest, PackageReader, PackageWriter, PhysicalUnit,
};
use m4d_render::{
    CameraView, ChannelAppearance, ENTRY_RESIDENT, ENTRY_RESIDENT_MASKED, Filtering, GpuPassTimer,
    LabelAtlas, Nv12OutputBuffer, OffscreenTarget, PageTableEntry, Projection, R8AlphaPackPass,
    RgbaToNv12Pass, SlicePlane, SlicePlane3d, SliceRenderArgs, VolumeRenderArgs,
    VolumeRenderParams, VolumeRenderer, read_staging_buffer,
};
use tempfile::tempdir;
use uuid::Uuid;

fn build_test_pkg(dir: &std::path::Path, intensity: IntensityType) -> std::path::PathBuf {
    let dest = dir.join("test_pkg.m4d");
    let max_u16 = intensity.max_value();
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "LifecycleTest".to_string(),
        dataset_description: "test".to_string(),
        dimensions_xyz: [64, 64, 64],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        intensity_type: intensity,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: if intensity == IntensityType::U16 {
                "u16".to_string()
            } else {
                "u8".to_string()
            },
            package_range: [0, max_u16],
            source_range: [0.0, f64::from(max_u16)],
            valid_observed_range: [0.0, f64::from(max_u16)],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    let key = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    match intensity {
        IntensityType::U16 => {
            let mut vox = vec![0u16; BRICK_PAYLOAD_VOXELS];
            for lz in 16..48usize {
                for ly in 16..48usize {
                    for lx in 16..48usize {
                        vox[(lz * 66 + ly) * 66 + lx] = 50000;
                    }
                }
            }
            writer.write_brick_u16(key, &vox).unwrap();
        }
        IntensityType::U8 => {
            let mut vox = vec![0u8; BRICK_PAYLOAD_VOXELS];
            for lz in 16..48usize {
                for ly in 16..48usize {
                    for lx in 16..48usize {
                        vox[(lz * 66 + ly) * 66 + lx] = 220;
                    }
                }
            }
            writer.write_brick_u8(key, &vox).unwrap();
        }
    }
    let h = vec![1u64; intensity.histogram_bins()];
    writer.finish(&[h], true).unwrap();
    dest
}

#[test]
fn resize_atlas_budget_clears_page_table_and_scalar_clear_resets_masks() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg_dir = build_test_pkg(dir.path(), IntensityType::U16);
    let reader = PackageReader::open(&pkg_dir).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 128 * 1024 * 1024).unwrap();
    let key = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 0,
        by: 0,
        bz: 0,
    };
    let raw = reader.read_brick_raw_bytes(key).unwrap().unwrap();
    let mask_all_valid = vec![u32::MAX; BRICK_MASK_WORDS];
    let slot = renderer
        .atlas_mut()
        .upload_brick(gpu, key, &raw.scalar, Some(&mask_all_valid), 0, 50000)
        .unwrap();
    assert!(slot.mask_slot.is_some());
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: PageTableEntry::pack_page_slot(slot.page, slot.local_slot),
            min_max: PageTableEntry::pack_min_max(0, 50000),
            flags: ENTRY_RESIDENT_MASKED,
            _pad: 0,
        }],
    );
    assert!(
        renderer.page_table().entries().iter().any(|e| e.flags != 0),
        "page table must contain the uploaded brick before resize"
    );

    let app = vec![ChannelAppearance::default_for_channel(0, 0.0, 65535.0)];
    renderer.update_channels(gpu, &app, IntensityType::U16);

    let target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let center = DVec3::splat(32.0);
    let view = CameraView {
        eye_world: center + DVec3::new(0.0, 0.0, 160.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport: [64, 64],
        near: 0.1,
        far: 1000.0,
    };
    let params = VolumeRenderParams {
        background_srgb: [0.1, 0.2, 0.3],
        show_bounding_box: false,
        show_clipping_box: false,
        show_axes: false,
        ..VolumeRenderParams::default()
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

    assert!(renderer.has_atlas_bind_group());
    let rebuilt = renderer
        .resize_atlas_budget(gpu, 512 * 1024 * 1024)
        .unwrap();
    assert!(rebuilt, "budget tier change must rebuild ScalarAtlas");
    assert!(
        !renderer.has_atlas_bind_group(),
        "resize_atlas_budget must drop cached atlas_bg immediately so old 3D pages are not pinned during re-upload"
    );
    assert!(
        renderer.page_table().entries().iter().all(|e| e.flags == 0),
        "resize_atlas_budget must clear GPU page_table so DirectBrickDir rebuilds empty"
    );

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
    let rgba = target.read_rgba8(gpu).unwrap();
    let expected_bg = [
        (0.1_f32 * 255.0).round() as i32,
        (0.2_f32 * 255.0).round() as i32,
        (0.3_f32 * 255.0).round() as i32,
    ];
    for px in rgba.chunks_exact(4) {
        assert!((i32::from(px[0]) - expected_bg[0]).abs() <= 2);
        assert!((i32::from(px[1]) - expected_bg[1]).abs() <= 2);
        assert!((i32::from(px[2]) - expected_bg[2]).abs() <= 2);
    }

    let mask_zero = vec![0u32; BRICK_MASK_WORDS];
    let slot_before = renderer
        .atlas_mut()
        .upload_brick(gpu, key, &raw.scalar, Some(&mask_zero), 0, 50000)
        .unwrap();
    assert!(slot_before.mask_slot.is_some());
    let global_slot = u64::from(
        slot_before.page * renderer.atlas().layout().slots_per_page + slot_before.local_slot,
    );
    let read_header_word = |renderer: &VolumeRenderer| -> u32 {
        let stg = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mask-hdr-readback"),
            size: 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("mask-hdr-copy"),
            });
        enc.copy_buffer_to_buffer(
            renderer.atlas().mask_pool_buffer(),
            global_slot * 4,
            &stg,
            0,
            4,
        );
        gpu.queue.submit(Some(enc.finish()));
        let bytes = read_staging_buffer(gpu, &stg, 4).unwrap();
        u32::from_le_bytes(bytes.try_into().unwrap())
    };
    assert_ne!(
        read_header_word(&renderer),
        0,
        "masked upload must write a non-zero mask header offset into mask_pool"
    );
    let gen_before = renderer.atlas().generation();
    renderer.atlas_mut().clear(gpu);
    assert_eq!(renderer.atlas().resident_count(), 0);
    assert_ne!(
        renderer.atlas().generation(),
        gen_before,
        "ScalarAtlas::clear must bump generation"
    );
    assert_eq!(
        read_header_word(&renderer),
        0,
        "ScalarAtlas::clear must zero GPU mask header words"
    );
    let slot_after = renderer
        .atlas_mut()
        .upload_brick(gpu, key, &raw.scalar, None, 0, 50000)
        .unwrap();
    assert_eq!(slot_after.page, slot_before.page);
    assert_eq!(slot_after.local_slot, slot_before.local_slot);
    assert!(slot_after.mask_slot.is_none());
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: PageTableEntry::pack_page_slot(slot_after.page, slot_after.local_slot),
            min_max: PageTableEntry::pack_min_max(0, 50000),
            flags: ENTRY_RESIDENT,
            _pad: 0,
        }],
    );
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
    let rgba_after = target.read_rgba8(gpu).unwrap();
    let any_bright = rgba_after.chunks_exact(4).any(|px| {
        i32::from(px[0]) > expected_bg[0] + 40
            || i32::from(px[1]) > expected_bg[1] + 40
            || i32::from(px[2]) > expected_bg[2] + 40
    });
    assert!(
        any_bright,
        "re-uploaded unmasked brick after ScalarAtlas::clear must render bright voxels"
    );
}

#[test]
fn label_atlas_erase_repaint_preserves_mru_chunk() {
    let gpu = shared_gpu();
    let mut atlas = LabelAtlas::new(gpu, 1).unwrap();
    let cap = atlas.capacity();
    assert!(cap >= 4);

    let core_len = (BRICK_CORE_DIM as usize).pow(3);
    let non_empty = vec![1u16; core_len];
    let empty = vec![0u16; core_len];
    let key_for = |bx: u32| BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx,
        by: 0,
        bz: 0,
    };

    for _ in 0..1100 {
        atlas.upload_chunk(gpu, key_for(0), &non_empty).unwrap();
        atlas.upload_chunk(gpu, key_for(0), &empty).unwrap();
    }
    assert!(!atlas.is_resident(key_for(0)));

    for bx in 1..cap as u32 {
        atlas.upload_chunk(gpu, key_for(bx), &non_empty).unwrap();
    }
    atlas.upload_chunk(gpu, key_for(0), &non_empty).unwrap();
    assert!(atlas.is_resident(key_for(0)));

    atlas
        .upload_chunk(gpu, key_for(cap as u32), &non_empty)
        .unwrap();
    assert!(
        atlas.is_resident(key_for(0)),
        "repainted MRU chunk K0 must NOT be evicted by stale LRU entry"
    );
    assert!(
        !atlas.is_resident(key_for(1)),
        "true LRU chunk K1 must be evicted when atlas overflows"
    );
    assert!(atlas.is_resident(key_for(cap as u32)));
}

#[test]
fn render_cache_evicts_destroyed_targets_and_clears_unused_sp3d() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg_dir = build_test_pkg(dir.path(), IntensityType::U8);
    let reader = PackageReader::open(&pkg_dir).unwrap();
    let manifest = reader.manifest();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);
    let app = vec![ChannelAppearance::default_for_channel(0, 0.0, 255.0)];
    renderer.update_channels(gpu, &app, IntensityType::U8);

    let mut t1 = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let slice_t = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let center = DVec3::splat(32.0);
    let plane = SlicePlane {
        origin_world: center,
        u_axis: DVec3::X,
        v_axis: DVec3::Y,
        half_extent_uv: [32.0, 32.0],
        viewport: [64, 64],
    };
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
        &slice_t,
    );
    let view = CameraView {
        eye_world: center + DVec3::new(0.0, 0.0, 140.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport: [64, 64],
        near: 0.1,
        far: 1000.0,
    };
    let params = VolumeRenderParams::default();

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
            slice_planes_3d: &[SlicePlane3d {
                plane,
                texture_view: slice_t.color_view(),
                texture_id: slice_t.unique_id(),
            }],
            hover: None,
        },
        &t1,
    );
    assert_eq!(renderer.cached_bind_group_counts(), (1, 1));

    assert!(t1.ensure_size(gpu, 80, 80).unwrap());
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
        &t1,
    );
    assert_eq!(
        renderer.cached_bind_group_counts(),
        (1, 0),
        "resized target must evict old volume bind group and unused sp3d slot must drop its bind group"
    );

    let t2 = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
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
        &t2,
    );
    assert_eq!(renderer.cached_bind_group_counts(), (2, 0));

    drop(t2);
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
        &t1,
    );
    assert_eq!(
        renderer.cached_bind_group_counts(),
        (1, 0),
        "dropped OffscreenTarget must be evicted from RenderCache on next render"
    );

    let t3 = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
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
        &t3,
    );
    assert_eq!(renderer.cached_bind_group_counts(), (2, 0));
    drop(t3);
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
        &slice_t,
    );
    assert_eq!(
        renderer.cached_bind_group_counts(),
        (1, 0),
        "2D-only render_slice must also evict dropped 3D/VR OffscreenTargets from RenderCache"
    );
}

fn solid_rgba_texture(
    gpu: &m4d_render::GpuContext,
    w: u32,
    h: u32,
    rgba: [u8; 4],
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("solid-test-tex"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        data.extend_from_slice(&rgba);
    }
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

#[test]
fn target_clamp_zero_readback_profiler_overflow_and_batched_nv12_alpha_uniforms() {
    let gpu = shared_gpu();

    let mut t_zero = OffscreenTarget::new(gpu, 0, 0, false).unwrap();
    assert_eq!(t_zero.size(), [1, 1]);
    let max_d = gpu.capabilities.max_texture_dimension_2d;
    assert!(
        t_zero
            .ensure_size(gpu, max_d.saturating_add(128), 1)
            .unwrap()
    );
    assert_eq!(t_zero.size(), [max_d, 1]);

    assert!(
        gpu.read_rgba8_texture(t_zero.color_texture(), 0, 1)
            .is_err(),
        "zero-width readback must return Err instead of panicking"
    );
    assert!(
        gpu.read_rgba8_texture(t_zero.color_texture(), 1, 0)
            .is_err(),
        "zero-height readback must return Err instead of panicking"
    );
    assert!(
        gpu.read_rgba8_texture(t_zero.color_texture(), max_d, 2)
            .is_err(),
        "oversized readback exceeding texture height must return Err"
    );

    if let Some(mut timer) = GpuPassTimer::new(gpu, 1) {
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("timer-overflow-test"),
            });
        {
            let ts = timer.compute_pass_writes("pass_0");
            assert!(ts.is_some());
            let _pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("noop-pass-0"),
                timestamp_writes: ts,
            });
        }
        assert!(
            timer.compute_pass_writes("pass_1_overflow").is_none(),
            "GpuPassTimer must return None on overflow instead of panicking"
        );
        gpu.queue.submit(Some(enc.finish()));
        let results = timer.resolve_and_read(gpu).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, "pass_0");
        assert!(
            timer.compute_pass_writes("pass_reused").is_some(),
            "GpuPassTimer must be reusable after resolve_and_read"
        );
    }

    let nv12 = RgbaToNv12Pass::new(gpu);
    let (_t_white, v_white) = solid_rgba_texture(gpu, 16, 16, [255, 255, 255, 255]);
    let (_t_black, v_black) = solid_rgba_texture(gpu, 16, 16, [0, 0, 0, 255]);
    let (_t_red, v_red) = solid_rgba_texture(gpu, 16, 16, [255, 0, 0, 255]);

    let out_single = Nv12OutputBuffer::new(gpu, 16, 16);
    let out_stereo = Nv12OutputBuffer::new(gpu, 32, 16);
    let len_single = RgbaToNv12Pass::nv12_byte_size(16, 16);
    let len_stereo = RgbaToNv12Pass::nv12_byte_size(32, 16);
    let stg_single = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("nv12-stg-single"),
        size: len_single,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let stg_stereo = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("nv12-stg-stereo"),
        size: len_stereo,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("batched-nv12"),
        });
    nv12.encode_single(gpu, &mut enc, &v_white, [16, 16], out_single.buffer());
    nv12.encode_stereo_sbs(
        gpu,
        &mut enc,
        &v_black,
        &v_red,
        [16, 16],
        out_stereo.buffer(),
    );
    enc.copy_buffer_to_buffer(out_single.buffer(), 0, &stg_single, 0, len_single);
    enc.copy_buffer_to_buffer(out_stereo.buffer(), 0, &stg_stereo, 0, len_stereo);
    gpu.queue.submit(Some(enc.finish()));

    let bytes_single = read_staging_buffer(gpu, &stg_single, len_single as usize).unwrap();
    let bytes_stereo = read_staging_buffer(gpu, &stg_stereo, len_stereo as usize).unwrap();
    assert!(
        bytes_single[..256].iter().all(|&y| y >= 253),
        "first batched NV12 pass (white single) must not be clobbered by second pass uniforms"
    );
    assert!(
        bytes_stereo[0..16].iter().all(|&y| y <= 2),
        "second batched NV12 pass left eye must be black"
    );
    assert!(
        bytes_stereo[16..32]
            .iter()
            .all(|&y| (i32::from(y) - 54).abs() <= 2),
        "second batched NV12 pass right eye must be BT.709 red luma (~54)"
    );

    let alpha_pass = R8AlphaPackPass::new(gpu);
    let (_ta1, va1) = solid_rgba_texture(gpu, 16, 16, [0, 0, 0, 64]);
    let (_ta2, va2) = solid_rgba_texture(gpu, 16, 16, [0, 0, 0, 128]);
    let (_ta3, va3) = solid_rgba_texture(gpu, 32, 16, [0, 0, 0, 192]);
    let (_ta4, va4) = solid_rgba_texture(gpu, 32, 16, [0, 0, 0, 255]);
    let a_len1 = R8AlphaPackPass::byte_size(32, 16);
    let a_len2 = R8AlphaPackPass::byte_size(64, 16);
    let a_out1 = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("alpha-out-1"),
        size: a_len1,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let a_out2 = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("alpha-out-2"),
        size: a_len2,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let a_stg1 = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("alpha-stg-1"),
        size: a_len1,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let a_stg2 = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("alpha-stg-2"),
        size: a_len2,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut a_enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("batched-alpha"),
        });
    alpha_pass.encode_stereo_sbs(gpu, &mut a_enc, &va1, &va2, [16, 16], &a_out1);
    alpha_pass.encode_stereo_sbs(gpu, &mut a_enc, &va3, &va4, [32, 16], &a_out2);
    a_enc.copy_buffer_to_buffer(&a_out1, 0, &a_stg1, 0, a_len1);
    a_enc.copy_buffer_to_buffer(&a_out2, 0, &a_stg2, 0, a_len2);
    gpu.queue.submit(Some(a_enc.finish()));

    let a_bytes1 = read_staging_buffer(gpu, &a_stg1, a_len1 as usize).unwrap();
    let a_bytes2 = read_staging_buffer(gpu, &a_stg2, a_len2 as usize).unwrap();
    assert!(a_bytes1[0..16].iter().all(|&v| v == 64));
    assert!(a_bytes1[16..32].iter().all(|&v| v == 128));
    assert!(a_bytes2[0..32].iter().all(|&v| v == 192));
    assert!(a_bytes2[32..64].iter().all(|&v| v == 255));
}
