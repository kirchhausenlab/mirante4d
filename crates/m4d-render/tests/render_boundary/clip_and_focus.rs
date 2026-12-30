use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{IntensityType, PackageReader};
use m4d_render::{
    CameraView, ChannelAppearance, ClipBounds, Colormap, Filtering, HoverAid, LightingParams,
    OffscreenTarget, Projection, R8AlphaPackPass, RenderMode, VolumePickQuery, VolumeRenderArgs,
    VolumeRenderParams, VolumeRenderer, pick_volume_ray_cached,
};
use m4d_testkit::packages::build_sphere_pkg;
use tempfile::tempdir;

#[test]
fn passthrough_premultiplied_alpha_r8_pack_and_half_space_clip_plane_picking() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let (pkg, raw_brick) = build_sphere_pkg(
        dir.path(),
        "passthrough_clip",
        DVec3::splat(32.0),
        18.0,
        50000,
        false,
    );
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(32.0, 32.0, 120.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45f64.to_radians(),
        },
        viewport: [64, 64],
        near: 0.5,
        far: 500.0,
    };
    let pt_params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        passthrough_alpha: true,
        ..Default::default()
    };
    let base_app = ChannelAppearance {
        visible: true,
        mode: RenderMode::Mip,
        colormap: Colormap::Tint,
        color: [0.0, 1.0, 0.2],
        window_low: 0.0,
        window_high: 65535.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 0.04,
        iso_low: 30000.0,
        iso_high: 65535.0,
        invert: false,
    };
    let c_idx = (32 * 64 + 32) * 4;

    renderer.update_channels(gpu, &[base_app], IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &pt_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let mip_px = target.read_rgba8(gpu).unwrap();
    assert!(mip_px[c_idx + 1] > 180 && mip_px[c_idx + 3] == 0 && mip_px[0..4] == [0, 0, 0, 0]);

    renderer.update_channels(
        gpu,
        &[ChannelAppearance {
            mode: RenderMode::Dvr,
            ..base_app
        }],
        IntensityType::U16,
    );
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &pt_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let dvr_px = target.read_rgba8(gpu).unwrap();
    assert!(dvr_px[c_idx + 3] > 20 && dvr_px[c_idx + 3] < 250 && dvr_px[0..4] == [0, 0, 0, 0]);

    let iso_app = ChannelAppearance {
        mode: RenderMode::Iso,
        color: [1.0, 1.0, 1.0],
        ..base_app
    };
    renderer.update_channels(gpu, &[iso_app], IntensityType::U16);
    let hover = HoverAid {
        world_pos: DVec3::new(10.0, 56.0, 32.0),
        radius_world: 6.0,
        color_srgb: [1.0, 0.9, 0.2],
        tangent_normal: None,
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &pt_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: Some(&hover),
        },
        &target,
    );
    let iso_px = target.read_rgba8(gpu).unwrap();
    assert_eq!(iso_px[c_idx + 3], 255);
    assert!(iso_px.as_chunks::<4>().0.iter().enumerate().any(|(i, p)| {
        let (x, y) = (i % 64, i / 64);
        x < 24 && y < 24 && p[3] >= 200 && p[0] > 150
    }));

    let r8 = R8AlphaPackPass::new(gpu)
        .pack_stereo_sbs_blocking(gpu, target.color_view(), target.color_view(), [64, 64])
        .unwrap();
    assert_eq!(r8.len(), 128 * 64);
    assert_eq!((r8[32 * 128 + 32], r8[32 * 128 + 96], r8[0]), (255, 255, 0));

    let cut_n = DVec3::new(0.6, 0.0, -0.8).normalize();
    let clip_plane = [cut_n.x, cut_n.y, cut_n.z, -cut_n.dot(DVec3::splat(32.0))];
    let light_dir = -cut_n;
    let clip_params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        clip_plane: Some(clip_plane),
        lighting: LightingParams {
            direction_view: [light_dir.x as f32, light_dir.y as f32, light_dir.z as f32],
            ambient: 0.2,
            diffuse: 0.8,
            specular: 0.0,
            tied_to_camera: false,
            world_direction_override: None,
        },
        ..Default::default()
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &clip_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px = target.read_rgba8(gpu).unwrap();
    let center_r = px[(32 * 64 + 32) * 4];
    let near_r = px[(32 * 64 + 34) * 4];
    assert!(center_r > 235 && center_r.abs_diff(near_r) <= 4);

    let pick = pick_volume_ray_cached(
        manifest,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Trilinear,
            clip: &ClipBounds::default(),
            clip_plane: Some(clip_plane),
            appearances: &[iso_app],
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
    assert!(pick.hit && (pick.world_pos.z - 32.0).abs() < 1.5);
    assert!((pick.surface_normal.unwrap() - (-cut_n)).length() < 1e-3);
}

#[test]
fn direct_brick_dir_nonzero_origin_and_focus_box_wireframe_match_oracle() {
    use m4d_format::BrickKey;
    use m4d_render::{ENTRY_RESIDENT, PageTableEntry};
    use m4d_testkit::packages::build_4d_2lod_multibrick_pkg;

    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let app = ChannelAppearance {
        visible: true,
        mode: RenderMode::Mip,
        colormap: Colormap::Tint,
        color: [1.0, 1.0, 1.0],
        window_low: 0.0,
        window_high: 255.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 0.1,
        iso_low: 80.0,
        iso_high: 255.0,
        invert: false,
    };
    let hidden = ChannelAppearance {
        visible: false,
        ..app
    };

    let roi_clip = ClipBounds {
        min_norm: [0.5, 0.5, 0.5],
        max_norm: [0.75, 0.75, 1.0],
    };
    let view = CameraView {
        eye_world: DVec3::new(160.0, 160.0, 320.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport: [64, 64],
        near: 0.1,
        far: 1000.0,
    };
    let params = VolumeRenderParams {
        clip: roi_clip,
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        ..Default::default()
    };

    let mut ref_renderer =
        VolumeRenderer::new(gpu, manifest.intensity_type, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut ref_renderer);
    ref_renderer.update_channels(gpu, &[app, hidden], manifest.intensity_type);
    let ref_target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    ref_renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &ref_target,
    );
    let ref_px = ref_target.read_rgba8(gpu).unwrap();

    let mut sub_renderer =
        VolumeRenderer::new(gpu, manifest.intensity_type, 32 * 1024 * 1024).unwrap();
    let key = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 2,
        by: 2,
        bz: 1,
    };
    let rec = reader.lookup_brick(key).unwrap();
    let raw = reader.read_brick_raw_bytes(key).unwrap().unwrap();
    let slot = sub_renderer
        .atlas_mut()
        .upload_brick(
            gpu,
            key,
            &raw.scalar,
            raw.valid_mask.as_deref(),
            rec.min_val,
            rec.max_val,
        )
        .unwrap();
    sub_renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 2,
            by: 2,
            bz: 1,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: PageTableEntry::pack_page_slot(slot.page, slot.local_slot),
            min_max: PageTableEntry::pack_min_max(rec.min_val, rec.max_val),
            flags: ENTRY_RESIDENT,
            _pad: 0,
        }],
    );
    sub_renderer.update_channels(gpu, &[app, hidden], manifest.intensity_type);
    let sub_target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    sub_renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &sub_target,
    );
    let sub_px = sub_target.read_rgba8(gpu).unwrap();

    let mut lit_ref = 0usize;
    let mut max_diff = 0u8;
    for (a, b) in ref_px.iter().zip(sub_px.iter()) {
        max_diff = max_diff.max(a.abs_diff(*b));
    }
    for px in ref_px.as_chunks::<4>().0 {
        if px[0] > 10 {
            lit_ref += 1;
        }
    }
    assert!(lit_ref > 100);
    assert!(
        max_diff <= 2,
        "sub-origin direct dir differed by {max_diff}"
    );

    let box_params = VolumeRenderParams {
        focus_box: Some(ClipBounds {
            min_norm: [0.25, 0.25, 0.25],
            max_norm: [0.75, 0.75, 0.75],
        }),
        ..params
    };
    let box_target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    sub_renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &box_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &box_target,
    );
    let box_px = box_target.read_rgba8(gpu).unwrap();
    let cyan_pixels = box_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[2] > 180 && p[1] > 160 && p[0] < 120)
        .count();
    assert!(
        cyan_pixels > 10,
        "expected cyan focus wireframe pixels, got {cyan_pixels}"
    );
}

#[test]
fn rotated_axes_overlay_renders_distinct_triad() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let (pkg_dir, _) = build_sphere_pkg(
        dir.path(),
        "rotated_axes",
        DVec3::splat(32.0),
        16.0,
        50000,
        false,
    );
    let reader = PackageReader::open(&pkg_dir).unwrap();
    let manifest = reader.manifest();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 32 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let channels = [ChannelAppearance {
        visible: false,
        ..ChannelAppearance::default_for_channel(0, 0.0, 65535.0)
    }];
    renderer.update_channels(gpu, &channels, IntensityType::U16);

    let center = m4d_format::dataset_physical_center(manifest);
    let view = CameraView {
        eye_world: center + DVec3::new(0.0, 0.0, -140.0),
        orientation: DQuat::from_rotation_y(std::f64::consts::PI),
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport: [128, 128],
        near: 1.0,
        far: 500.0,
    };

    let render_with_rot = |rot: DQuat| -> Vec<u8> {
        let target = OffscreenTarget::new_with_options(gpu, 128, 128, true, false).unwrap();
        let params = VolumeRenderParams {
            show_bounding_box: false,
            show_clipping_box: false,
            show_axes: true,
            axes_origin_world: Some(center),
            axes_rotation: rot,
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
        target.read_rgba8(gpu).unwrap()
    };

    let stage_px = render_with_rot(DQuat::IDENTITY);
    let glass_rot = DQuat::from_rotation_z(45.0_f64.to_radians());
    let glass_px = render_with_rot(glass_rot);

    let stage_lit = stage_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 100 || p[1] > 100 || p[2] > 100)
        .count();
    let glass_lit = glass_px
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 100 || p[1] > 100 || p[2] > 100)
        .count();
    let diff = stage_px
        .as_chunks::<4>()
        .0
        .iter()
        .zip(glass_px.as_chunks::<4>().0.iter())
        .filter(|(a, b)| {
            a[0].abs_diff(b[0]) > 40 || a[1].abs_diff(b[1]) > 40 || a[2].abs_diff(b[2]) > 40
        })
        .count();
    assert!(stage_lit > 10 && glass_lit > 10);
    assert!(
        diff > 20,
        "rotated axes must change rendered triad pixels (diff={diff})"
    );
}
