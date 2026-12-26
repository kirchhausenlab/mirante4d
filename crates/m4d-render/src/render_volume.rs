use crate::camera::CameraView;
use crate::context::GpuContext;
use crate::lut::srgb_to_linear;
use crate::params::{HoverAid, MAX_VOLUME_CHANNELS, OverlayLine, SlicePlane3d, VolumeRenderParams};
use crate::pipelines::create_uniform_buf;
use crate::profiler::GpuPassTimer;
use crate::renderer::{RenderCache, Sp3dSlot, VolumeRenderer};
use crate::shaders::{VolumeChTier, VolumePipelineKey};
use crate::target::OffscreenTarget;
use crate::tracks_gpu::{TrackSphereGpu, TrackSphereInstance, TrackSphereUniforms};
use crate::uniforms::{
    GeomUniforms, HoverUniforms, LineVertex, MAX_LOD_LEVELS, SlicePlane3dUniforms,
    VolumeUniformInput, VolumeUniforms, build_scene_line_vertices,
};
use m4d_format::{BRICK_CORE_DIM, Manifest};

pub struct VolumeRenderArgs<'a> {
    pub manifest: &'a Manifest,
    pub view: &'a CameraView,
    pub lod: u32,
    pub channel_count: u32,
    pub params: &'a VolumeRenderParams,
    pub extra_lines: &'a [OverlayLine],
    pub opaque_triangles: &'a [LineVertex],
    pub track_spheres: &'a [TrackSphereInstance],
    pub slice_planes_3d: &'a [SlicePlane3d<'a>],
    pub hover: Option<&'a HoverAid>,
}

struct Pass1Geometry {
    line_count: u32,
    line_bytes: Option<u64>,
    tri_count: u32,
    tri_bytes: Option<u64>,
    track_count: u32,
    track_bytes: Option<u64>,
    sp3d_count: usize,
}

impl VolumeRenderer {
    pub fn render_volume(
        &self,
        gpu: &GpuContext,
        args: &VolumeRenderArgs<'_>,
        target: &OffscreenTarget,
    ) {
        self.render_volume_profiled(gpu, args, target, None);
    }

    pub fn render_volume_profiled(
        &self,
        gpu: &GpuContext,
        args: &VolumeRenderArgs<'_>,
        target: &OffscreenTarget,
        mut timer: Option<&mut GpuPassTimer>,
    ) {
        let geom_color_view = target
            .geom_color_view()
            .expect("3D target requires geom color buffer");
        let geom_depth_view = target
            .geom_depth_view()
            .expect("3D target requires geom depth buffer");

        let geom_u = GeomUniforms {
            view_proj: args.view.camera_relative_view_proj().to_cols_array_2d(),
        };
        gpu.queue
            .write_buffer(&self.geom_uniform_buf, 0, bytemuck::bytes_of(&geom_u));

        let max_lod = args
            .manifest
            .levels
            .len()
            .min(MAX_LOD_LEVELS)
            .saturating_sub(1) as u32;
        let safe_lod = args.lod.min(max_lod);
        let label_lod = self
            .label_atlas
            .label_lod_3d()
            .unwrap_or(safe_lod)
            .max(safe_lod)
            .min(max_lod);

        let eff_vol_n = self
            .visible_channels
            .partition_point(|&ci| ci < args.channel_count)
            .min(MAX_VOLUME_CHANNELS);
        let vol_visible = &self.visible_channels[..eff_vol_n];
        let eff_vol_channels = eff_vol_n as u32;

        let mut cache = self.cache.borrow_mut();
        let (scalar_dir_dims, scalar_dir_origin, label_dir_dims) =
            self.sync_direct_dirs(gpu, &mut cache, args, safe_lod, label_lod, vol_visible);

        let layout = self.atlas.layout();
        let vol_u = VolumeUniforms::build(&VolumeUniformInput {
            manifest: args.manifest,
            view: args.view,
            lod: safe_lod,
            channel_count: eff_vol_channels,
            page_mask: self.page_table.mask(),
            page_max_probes: self.page_table.max_probes(),
            page_slots: layout.page_slots_xyz,
            page_texels: layout.page_texels_xyz,
            scalar_dir_dims,
            scalar_dir_origin,
            label_dir_dims,
            params: args.params,
        });
        gpu.queue
            .write_buffer(&self.volume_uniform_buf, 0, bytemuck::bytes_of(&vol_u));
        self.write_label_uniforms(gpu, label_lod);

        if let Some(h) = args.hover {
            let hu = HoverUniforms::build(args.view, h, args.params.foveation);
            gpu.queue
                .write_buffer(&self.hover_uniform_buf, 0, bytemuck::bytes_of(&hu));
        }

        self.ensure_atlas_bg(gpu, &mut cache);
        self.ensure_label_bg(gpu, &mut cache);
        let vol_bg_idx =
            self.ensure_volume_bg(gpu, &mut cache, target, geom_color_view, geom_depth_view);

        let pass1_geom = self.prepare_pass1_geometry(gpu, &mut cache, args);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("volume-2pass-encoder"),
            });
        self.encode_pass1_geometry(
            &mut encoder,
            &cache,
            &pass1_geom,
            args.params,
            (geom_color_view, geom_depth_view),
            timer.as_deref_mut(),
        );

        let vol_key = VolumePipelineKey {
            tier: VolumeChTier::for_channels(eff_vol_channels),
            mode: self.mode_family,
        };
        let vol_pipeline = cache
            .volume_pipelines
            .entry(vol_key)
            .or_insert_with(|| self.pipelines.build_volume_pipeline(gpu, vol_key));
        let sz = target.size();
        {
            let ts = timer.and_then(|t| t.compute_pass_writes("pass2_volume"));
            let mut pass2 = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("volume-pass2"),
                timestamp_writes: ts,
            });
            pass2.set_pipeline(vol_pipeline);
            pass2.set_bind_group(0, cache.atlas_bg.as_ref().unwrap(), &[]);
            pass2.set_bind_group(1, &cache.volume_bgs[vol_bg_idx].bg, &[]);
            pass2.set_bind_group(2, cache.label_bg.as_ref().unwrap(), &[]);
            pass2.dispatch_workgroups(sz[0].div_ceil(8), sz[1].div_ceil(8), 1);
        }
        if let Some(vol_cache) = target.volume_cache_texture() {
            encoder.copy_texture_to_texture(
                vol_cache.as_image_copy(),
                target.color_texture().as_image_copy(),
                wgpu::Extent3d {
                    width: sz[0],
                    height: sz[1],
                    depth_or_array_layers: 1,
                },
            );
        }
        if args.hover.is_some() {
            self.encode_hover_pass(&mut encoder, target.color_view(), "volume-hover-pass");
        }
        gpu.queue.submit(Some(encoder.finish()));
    }

    fn sync_direct_dirs(
        &self,
        gpu: &GpuContext,
        cache: &mut RenderCache,
        args: &VolumeRenderArgs<'_>,
        safe_lod: u32,
        label_lod: u32,
        vol_visible: &[u32],
    ) -> ([u32; 4], [u32; 4], [u32; 4]) {
        let level = &args.manifest.levels[safe_lod as usize];
        let full_grid = level.brick_grid_xyz();
        let (origin_xyz, subgrid_xyz) = if args.params.clip.is_full() {
            ([0, 0, 0], full_grid)
        } else {
            let clip = args.params.clip.clamped();
            let mut bmin = [0u32; 3];
            let mut sub = [0u32; 3];
            for i in 0..3 {
                let dim = level.dimensions_xyz[i].max(1);
                let g = full_grid[i].max(1);
                let vlo = ((clip.min_norm[i] * f64::from(dim)).floor() as i64)
                    .clamp(0, i64::from(dim - 1)) as u32;
                let vhi = ((clip.max_norm[i] * f64::from(dim)).ceil() as i64 - 1)
                    .clamp(i64::from(vlo), i64::from(dim - 1)) as u32;
                let blo = (vlo / BRICK_CORE_DIM).min(g - 1);
                let bhi = (vhi / BRICK_CORE_DIM).min(g - 1);
                bmin[i] = blo;
                sub[i] = (bhi - blo) + 1;
            }
            (bmin, sub)
        };
        cache.scalar_dir.sync(
            gpu,
            &self.page_table,
            safe_lod,
            origin_xyz,
            subgrid_xyz,
            vol_visible,
        );
        let label_grid = args.manifest.levels[label_lod as usize].brick_grid_xyz();
        cache.label_dir.sync(
            gpu,
            self.label_atlas.page_table(),
            self.label_atlas.active_channel(),
            label_lod,
            label_grid,
            self.label_atlas.is_enabled(),
        );
        let (scalar_dir_dims, scalar_dir_origin) = if cache.scalar_dir.valid {
            (
                [
                    cache.scalar_dir.grid_xyz[0],
                    cache.scalar_dir.grid_xyz[1],
                    cache.scalar_dir.grid_xyz[2],
                    cache.scalar_dir.channel_stride,
                ],
                [
                    cache.scalar_dir.origin_xyz[0],
                    cache.scalar_dir.origin_xyz[1],
                    cache.scalar_dir.origin_xyz[2],
                    cache.scalar_dir.channel_count,
                ],
            )
        } else {
            ([0; 4], [0; 4])
        };
        let label_dir_dims = if cache.label_dir.valid {
            [
                cache.label_dir.grid_xyz[0],
                cache.label_dir.grid_xyz[1],
                cache.label_dir.grid_xyz[2],
                1,
            ]
        } else {
            [0; 4]
        };
        (scalar_dir_dims, scalar_dir_origin, label_dir_dims)
    }

    fn ensure_volume_bg(
        &self,
        gpu: &GpuContext,
        cache: &mut RenderCache,
        target: &OffscreenTarget,
        geom_color_view: &wgpu::TextureView,
        geom_depth_view: &wgpu::TextureView,
    ) -> usize {
        let scalar_gen = cache.scalar_dir.generation();
        let label_gen = cache.label_dir.generation();
        cache.volume_bgs.retain(|entry| {
            entry.alive.load(std::sync::atomic::Ordering::Acquire)
                && entry.key.1 == scalar_gen
                && entry.key.2 == label_gen
        });
        let vol_out_view = target.volume_cache_view().unwrap_or(target.color_view());
        let vol_bg_key = (target.unique_id(), scalar_gen, label_gen);
        if let Some(pos) = cache.volume_bgs.iter().position(|e| e.key == vol_bg_key) {
            return pos;
        }
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("volume-bg"),
            layout: &self.pipelines.volume_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.volume_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(geom_color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(geom_depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: cache.scalar_dir.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: cache.label_dir.buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(vol_out_view),
                },
            ],
        });
        if cache.volume_bgs.len() >= 8 {
            cache.volume_bgs.remove(0);
        }
        cache.volume_bgs.push(crate::renderer::VolumeBgEntry {
            key: vol_bg_key,
            alive: target.alive_flag(),
            bg,
        });
        cache.volume_bgs.len() - 1
    }

    fn prepare_pass1_geometry(
        &self,
        gpu: &GpuContext,
        cache: &mut RenderCache,
        args: &VolumeRenderArgs<'_>,
    ) -> Pass1Geometry {
        let line_verts =
            build_scene_line_vertices(args.manifest, args.view, args.params, args.extra_lines);
        let track_gpu: Vec<TrackSphereGpu> = args
            .track_spheres
            .iter()
            .map(|s| TrackSphereGpu::from_instance(args.view, s))
            .collect();
        if !track_gpu.is_empty() {
            let tu = TrackSphereUniforms::build(args.view);
            gpu.queue
                .write_buffer(&self.track_uniform_buf, 0, bytemuck::bytes_of(&tu));
        }

        let sp3d_count = args.slice_planes_3d.len();
        while cache.sp3d_slots.len() < sp3d_count {
            let buf =
                create_uniform_buf(gpu, "sp3d-u", std::mem::size_of::<SlicePlane3dUniforms>());
            cache.sp3d_slots.push(Sp3dSlot {
                buf,
                bg_key: 0,
                bg: None,
            });
        }
        for (slot, sp) in cache.sp3d_slots.iter_mut().zip(args.slice_planes_3d.iter()) {
            let spu =
                SlicePlane3dUniforms::build(args.manifest, args.view, &sp.plane, &args.params.clip);
            gpu.queue
                .write_buffer(&slot.buf, 0, bytemuck::bytes_of(&spu));
            if slot.bg_key != sp.texture_id || slot.bg.is_none() {
                slot.bg = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sp3d-bg"),
                    layout: &self.pipelines.slice_plane_3d_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: slot.buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(sp.texture_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                        },
                    ],
                }));
                slot.bg_key = sp.texture_id;
            }
        }
        for slot in &mut cache.sp3d_slots[sp3d_count..] {
            slot.bg = None;
            slot.bg_key = 0;
        }

        let line_bytes = cache.line_vbuf.upload(gpu, "geom-lines", &line_verts);
        let tri_bytes = cache
            .tri_vbuf
            .upload(gpu, "geom-tris", args.opaque_triangles);
        let track_bytes = cache
            .track_vbuf
            .upload(gpu, "track-spheres-inst", &track_gpu);

        Pass1Geometry {
            line_count: line_verts.len() as u32,
            line_bytes,
            tri_count: args.opaque_triangles.len() as u32,
            tri_bytes,
            track_count: track_gpu.len() as u32,
            track_bytes,
            sp3d_count,
        }
    }

    fn encode_pass1_geometry(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        cache: &RenderCache,
        geom: &Pass1Geometry,
        params: &VolumeRenderParams,
        targets: (&wgpu::TextureView, &wgpu::TextureView),
        timer: Option<&mut GpuPassTimer>,
    ) {
        let (geom_color_view, geom_depth_view) = targets;
        let bg_lin = if params.passthrough_alpha {
            [0.0, 0.0, 0.0]
        } else {
            [
                f64::from(srgb_to_linear(params.background_srgb[0])),
                f64::from(srgb_to_linear(params.background_srgb[1])),
                f64::from(srgb_to_linear(params.background_srgb[2])),
            ]
        };
        let clear_a = if params.passthrough_alpha { 0.0 } else { 1.0 };
        let ts = timer.and_then(|t| t.render_pass_writes("pass1_geom"));
        let mut pass1 = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("geom-pass1"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: geom_color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: bg_lin[0],
                        g: bg_lin[1],
                        b: bg_lin[2],
                        a: clear_a,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: geom_depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            occlusion_query_set: None,
            timestamp_writes: ts,
            multiview_mask: None,
        });
        if geom.sp3d_count > 0 {
            pass1.set_pipeline(&self.pipelines.slice_plane_3d_pipeline);
            for slot in cache.sp3d_slots.iter().take(geom.sp3d_count) {
                if let Some(ref bg) = slot.bg {
                    pass1.set_bind_group(0, bg, &[]);
                    pass1.draw(0..6, 0..1);
                }
            }
        }
        if let (Some(sz), Some(buf)) = (geom.tri_bytes, cache.tri_vbuf.buf.as_ref()) {
            pass1.set_pipeline(&self.pipelines.geom_tri_pipeline);
            pass1.set_bind_group(0, &self.geom_bg, &[]);
            pass1.set_vertex_buffer(0, buf.slice(0..sz));
            pass1.draw(0..geom.tri_count, 0..1);
        }
        if let (Some(sz), Some(buf)) = (geom.line_bytes, cache.line_vbuf.buf.as_ref()) {
            pass1.set_pipeline(&self.pipelines.geom_line_pipeline);
            pass1.set_bind_group(0, &self.geom_bg, &[]);
            pass1.set_vertex_buffer(0, buf.slice(0..sz));
            pass1.draw(0..geom.line_count, 0..1);
        }
        if let (Some(sz), Some(buf)) = (geom.track_bytes, cache.track_vbuf.buf.as_ref()) {
            pass1.set_pipeline(&self.pipelines.track_sphere_pipeline);
            pass1.set_bind_group(0, &self.track_bg, &[]);
            pass1.set_vertex_buffer(0, buf.slice(0..sz));
            pass1.draw(0..6, 0..geom.track_count);
        }
    }
}
