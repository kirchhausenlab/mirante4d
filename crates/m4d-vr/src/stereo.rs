use crate::lan::protocol::{CODEC_H264, CODEC_HEVC, CODEC_ZSTD_RGBA8};
use crate::session::{VrCompression, VrPreferences};
use m4d_render::{
    CameraView, GpuContext, HoverAid, LineVertex, OffscreenTarget, OverlayLine, R8AlphaPackPass,
    RenderError, RgbaToNv12Pass, SlicePlane3d, TrackSphereInstance, VolumeRenderArgs,
    VolumeRenderParams, VolumeRenderer, align_bytes_per_row, read_staging_buffer,
};
use m4d_video_enc::{
    EncoderBackendKind, EncoderConfig, LosslessEncoder, VideoCodec, VideoEncoder,
    create_hardware_encoder,
};
use std::time::{Duration, Instant};

pub struct StereoEncodedOutput {
    pub codec_tag: u8,
    pub is_keyframe: bool,
    pub eye_width: u32,
    pub eye_height: u32,
    pub video_payload: Vec<u8>,
    pub alpha_payload: Vec<u8>,
}

pub struct StereoFrameRequest<'a> {
    pub manifest: &'a m4d_format::Manifest,
    pub eye_views: [&'a CameraView; 2],
    pub eye_foveation: [m4d_render::FoveationParams; 2],
    pub lod: u32,
    pub channel_count: u32,
    pub params: &'a VolumeRenderParams,
    pub extra_lines: &'a [OverlayLine],
    pub eye_opaque_triangles: [&'a [LineVertex]; 2],
    pub track_spheres: &'a [TrackSphereInstance],
    pub slice_planes_3d: &'a [SlicePlane3d<'a>],
    pub hover: Option<&'a HoverAid>,
    pub passthrough: bool,
    pub force_idr: bool,
    pub motion_active: bool,
    pub now: Instant,
}

struct Nv12StagingRing {
    storage: wgpu::Buffer,
    staging: [wgpu::Buffer; 2],
    byte_size: u64,
    eye_size: [u32; 2],
    cursor: usize,
}

struct RgbaStagingRing {
    staging: [wgpu::Buffer; 2],
    bytes_per_row: u32,
    eye_size: [u32; 2],
    cursor: usize,
}

struct AlphaStagingRing {
    storage: wgpu::Buffer,
    staging: [wgpu::Buffer; 2],
    byte_size: u64,
    eye_size: [u32; 2],
    cursor: usize,
}

pub struct StereoPipeline {
    left_target: OffscreenTarget,
    right_target: OffscreenTarget,
    nv12_pass: RgbaToNv12Pass,
    alpha_pass: Option<R8AlphaPackPass>,
    nv12_ring: Option<Nv12StagingRing>,
    alpha_ring: Option<AlphaStagingRing>,
    rgba_ring: Option<RgbaStagingRing>,
    hw_encoder: Option<Box<dyn VideoEncoder>>,
    hw_failed_codecs: [bool; 2],
    lossless: LosslessEncoder,
    active_backend: EncoderBackendKind,
    active_codec: VideoCodec,
    active_eye_size: [u32; 2],
    encoder_dirty: bool,
    last_motion: Option<Instant>,
    prefs: VrPreferences,
    client_supports_h264: bool,
    client_supports_hevc: bool,
}

impl StereoPipeline {
    pub fn new(gpu: &GpuContext, prefs: VrPreferences) -> Result<Self, RenderError> {
        let sz = prefs.aligned_eye_size();
        let left_target = OffscreenTarget::new_with_options(gpu, sz, sz, true, false)?;
        let right_target = OffscreenTarget::new_with_options(gpu, sz, sz, true, false)?;
        let nv12_pass = RgbaToNv12Pass::new(gpu);
        let lossless = LosslessEncoder::new(EncoderConfig {
            width: sz * 2,
            height: sz,
            fps: 72,
            bitrate_bps: prefs.bitrate_mbps * 1_000_000,
            codec: VideoCodec::LosslessZstd,
            zstd_level: 1,
        })
        .map_err(|e| RenderError::Readback(e.to_string()))?;

        let mut pipe = Self {
            left_target,
            right_target,
            nv12_pass,
            alpha_pass: None,
            nv12_ring: None,
            alpha_ring: None,
            rgba_ring: None,
            hw_encoder: None,
            hw_failed_codecs: [false; 2],
            lossless,
            active_backend: EncoderBackendKind::LosslessZstd,
            active_codec: VideoCodec::LosslessZstd,
            active_eye_size: [sz, sz],
            encoder_dirty: false,
            last_motion: None,
            prefs,
            client_supports_h264: true,
            client_supports_hevc: false,
        };
        pipe.rebuild_encoder([sz, sz]);
        Ok(pipe)
    }

    pub fn set_client_caps(&mut self, supports_h264: bool, supports_hevc: bool) {
        if self.client_supports_h264 != supports_h264 || self.client_supports_hevc != supports_hevc
        {
            self.client_supports_h264 = supports_h264;
            self.client_supports_hevc = supports_hevc;
            self.hw_failed_codecs = [false; 2];
            self.encoder_dirty = true;
        }
    }

    pub fn reset_hw_failures(&mut self) {
        self.hw_failed_codecs = [false; 2];
        self.encoder_dirty = true;
    }

    pub fn set_preferences(&mut self, prefs: VrPreferences) {
        if self.prefs != prefs {
            let encoder_cfg_changed = self.prefs.compression != prefs.compression
                || self.prefs.bitrate_mbps != prefs.bitrate_mbps
                || self.prefs.eye_size != prefs.eye_size;
            if self.prefs.compression != prefs.compression
                || self.prefs.bitrate_mbps != prefs.bitrate_mbps
            {
                self.hw_failed_codecs = [false; 2];
            }
            self.prefs = prefs;
            if encoder_cfg_changed {
                self.encoder_dirty = true;
            }
        }
    }

    fn codec_fail_slot(codec: VideoCodec) -> Option<usize> {
        match codec {
            VideoCodec::H264 => Some(0),
            VideoCodec::Hevc => Some(1),
            VideoCodec::LosslessZstd => None,
        }
    }

    pub fn is_hw_codec_failed(&self, codec: VideoCodec) -> bool {
        Self::codec_fail_slot(codec).is_some_and(|i| self.hw_failed_codecs[i])
    }

    fn mark_hw_codec_failed(&mut self, codec: VideoCodec) {
        if let Some(i) = Self::codec_fail_slot(codec) {
            self.hw_failed_codecs[i] = true;
        }
    }

    pub fn fallback_active_codec(&mut self) -> bool {
        if self.active_codec == VideoCodec::LosslessZstd {
            return false;
        }
        self.mark_hw_codec_failed(self.active_codec);
        self.hw_encoder = None;
        self.encoder_dirty = false;
        self.rebuild_encoder(self.active_eye_size);
        true
    }

    pub fn force_idr(&mut self) {
        if let Some(ref mut hw) = self.hw_encoder {
            hw.force_idr();
        }
    }

    pub fn active_backend(&self) -> EncoderBackendKind {
        self.active_backend
    }

    pub fn active_eye_size(&self) -> [u32; 2] {
        self.active_eye_size
    }

    pub fn desired_eye_size(&mut self, motion_active: bool, now: Instant) -> [u32; 2] {
        let base = self.prefs.aligned_eye_size();
        if !self.prefs.interactive_scale {
            return [base, base];
        }
        if motion_active {
            self.last_motion = Some(now);
        }
        let scaling = motion_active
            || self
                .last_motion
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(120));
        if scaling {
            let scaled = (((base as f32) * 0.75) as u32 / 16).max(24) * 16;
            [scaled, scaled]
        } else {
            [base, base]
        }
    }

    pub fn needs_settle_redraw(&self, now: Instant) -> bool {
        self.prefs.interactive_scale
            && self
                .last_motion
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(160))
    }

    fn rebuild_encoder(&mut self, eye_size: [u32; 2]) {
        self.active_eye_size = eye_size;
        let candidates: Vec<VideoCodec> = match self.prefs.compression {
            VrCompression::LosslessZstd => Vec::new(),
            VrCompression::H264 => {
                if self.client_supports_h264 {
                    vec![VideoCodec::H264]
                } else {
                    Vec::new()
                }
            }
            VrCompression::Hevc => {
                let mut v = Vec::new();
                if self.client_supports_hevc {
                    v.push(VideoCodec::Hevc);
                }
                if self.client_supports_h264 {
                    v.push(VideoCodec::H264);
                }
                v
            }
            VrCompression::AutoHardware => {
                let mut v = Vec::new();
                if self.client_supports_h264 {
                    v.push(VideoCodec::H264);
                }
                if self.client_supports_hevc {
                    v.push(VideoCodec::Hevc);
                }
                v
            }
        };

        for desired_codec in candidates {
            if self.is_hw_codec_failed(desired_codec) {
                continue;
            }
            let cfg = EncoderConfig {
                width: eye_size[0] * 2,
                height: eye_size[1],
                fps: 72,
                bitrate_bps: self.prefs.bitrate_mbps.clamp(8, 120) * 1_000_000,
                codec: desired_codec,
                zstd_level: 1,
            };
            if let Some(ref mut enc) = self.hw_encoder
                && enc.codec() == desired_codec
                && enc.reconfigure(cfg).is_ok()
            {
                self.active_backend = enc.backend();
                self.active_codec = enc.codec();
                return;
            }
            self.hw_encoder = None;
            match create_hardware_encoder(cfg) {
                Ok(enc) => {
                    self.active_backend = enc.backend();
                    self.active_codec = enc.codec();
                    self.hw_encoder = Some(enc);
                    return;
                }
                Err(_) => {
                    self.hw_encoder = None;
                    self.mark_hw_codec_failed(desired_codec);
                }
            }
        }
        self.hw_encoder = None;
        self.active_backend = EncoderBackendKind::LosslessZstd;
        self.active_codec = VideoCodec::LosslessZstd;
    }

    fn ensure_nv12_ring(&mut self, gpu: &GpuContext, eye_size: [u32; 2]) {
        if self
            .nv12_ring
            .as_ref()
            .is_some_and(|r| r.eye_size == eye_size)
        {
            return;
        }
        let byte_size = RgbaToNv12Pass::nv12_byte_size(eye_size[0] * 2, eye_size[1]);
        let storage = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vr-nv12-storage"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let make_staging = |label| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: byte_size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        self.nv12_ring = Some(Nv12StagingRing {
            storage,
            staging: [make_staging("vr-nv12-stg-0"), make_staging("vr-nv12-stg-1")],
            byte_size,
            eye_size,
            cursor: 0,
        });
    }

    fn ensure_rgba_ring(&mut self, gpu: &GpuContext, eye_size: [u32; 2]) {
        if self
            .rgba_ring
            .as_ref()
            .is_some_and(|r| r.eye_size == eye_size)
        {
            return;
        }
        let bpr = align_bytes_per_row(eye_size[0] * 4);
        let eye_bytes = u64::from(bpr) * u64::from(eye_size[1]);
        let make_staging = |label| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: eye_bytes * 2,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        self.rgba_ring = Some(RgbaStagingRing {
            staging: [make_staging("vr-rgba-stg-0"), make_staging("vr-rgba-stg-1")],
            bytes_per_row: bpr,
            eye_size,
            cursor: 0,
        });
    }

    pub fn render_and_encode(
        &mut self,
        gpu: &GpuContext,
        renderer: &VolumeRenderer,
        req: &StereoFrameRequest<'_>,
    ) -> Result<StereoEncodedOutput, RenderError> {
        let eye_size = self.desired_eye_size(req.motion_active, req.now);
        let targets_changed = self.left_target.size() != eye_size
            || self.right_target.size() != eye_size
            || self.active_eye_size != eye_size;
        if targets_changed || self.encoder_dirty {
            self.left_target
                .ensure_size(gpu, eye_size[0], eye_size[1])?;
            self.right_target
                .ensure_size(gpu, eye_size[0], eye_size[1])?;
            self.rebuild_encoder(eye_size);
            self.encoder_dirty = false;
        }

        let targets = [&self.left_target, &self.right_target];
        for (i, target) in targets.iter().enumerate() {
            let mut view = *req.eye_views[i];
            view.viewport = eye_size;
            let mut eye_params = *req.params;
            eye_params.foveation = req.eye_foveation[i];
            eye_params.passthrough_alpha = req.passthrough;
            renderer.render_volume(
                gpu,
                &VolumeRenderArgs {
                    manifest: req.manifest,
                    view: &view,
                    lod: req.lod,
                    channel_count: req.channel_count,
                    params: &eye_params,
                    extra_lines: req.extra_lines,
                    opaque_triangles: req.eye_opaque_triangles[i],
                    track_spheres: req.track_spheres,
                    slice_planes_3d: req.slice_planes_3d,
                    hover: req.hover,
                },
                target,
            );
        }

        if self.hw_encoder.is_some() {
            self.ensure_nv12_ring(gpu, eye_size);
            if req.passthrough {
                self.ensure_alpha_resources(gpu, eye_size);
            }
            let nv12_ring = self.nv12_ring.as_mut().unwrap();
            let nv12_slot = nv12_ring.cursor;
            nv12_ring.cursor = 1 - nv12_ring.cursor;

            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("vr-nv12-and-alpha-pack"),
                });
            self.nv12_pass.encode_stereo_sbs(
                gpu,
                &mut encoder,
                self.left_target.color_view(),
                self.right_target.color_view(),
                eye_size,
                &nv12_ring.storage,
            );
            encoder.copy_buffer_to_buffer(
                &nv12_ring.storage,
                0,
                &nv12_ring.staging[nv12_slot],
                0,
                nv12_ring.byte_size,
            );

            let alpha_slot = if req.passthrough {
                let pass = self.alpha_pass.as_ref().unwrap();
                let ring = self.alpha_ring.as_mut().unwrap();
                let slot = ring.cursor;
                ring.cursor = 1 - ring.cursor;
                pass.encode_stereo_sbs(
                    gpu,
                    &mut encoder,
                    self.left_target.color_view(),
                    self.right_target.color_view(),
                    eye_size,
                    &ring.storage,
                );
                encoder.copy_buffer_to_buffer(
                    &ring.storage,
                    0,
                    &ring.staging[slot],
                    0,
                    ring.byte_size,
                );
                Some(slot)
            } else {
                None
            };

            gpu.queue.submit(Some(encoder.finish()));

            let nv12 = read_staging_buffer(
                gpu,
                &self.nv12_ring.as_ref().unwrap().staging[nv12_slot],
                self.nv12_ring.as_ref().unwrap().byte_size as usize,
            )?;
            let alpha_payload = if let Some(slot) = alpha_slot {
                let ring = self.alpha_ring.as_ref().unwrap();
                let alpha = read_staging_buffer(gpu, &ring.staging[slot], ring.byte_size as usize)?;
                self.lossless
                    .encode_r8(&alpha, eye_size[0] * 2, eye_size[1])
                    .map_err(|e| RenderError::Readback(e.to_string()))?
            } else {
                Vec::new()
            };

            let mut force_idr = req.force_idr;
            while let Some(ref mut hw) = self.hw_encoder {
                match hw.encode_nv12(&nv12, force_idr) {
                    Ok(pkt) => {
                        let codec_tag = match pkt.codec {
                            VideoCodec::H264 => CODEC_H264,
                            VideoCodec::Hevc => CODEC_HEVC,
                            VideoCodec::LosslessZstd => CODEC_ZSTD_RGBA8,
                        };
                        return Ok(StereoEncodedOutput {
                            codec_tag,
                            is_keyframe: pkt.is_keyframe,
                            eye_width: eye_size[0],
                            eye_height: eye_size[1],
                            video_payload: pkt.data,
                            alpha_payload,
                        });
                    }
                    Err(_) => {
                        let failed_codec = hw.codec();
                        self.hw_encoder = None;
                        self.mark_hw_codec_failed(failed_codec);
                        self.rebuild_encoder(eye_size);
                        self.encoder_dirty = false;
                        force_idr = true;
                    }
                }
            }
        }

        let sbs_rgba = self.read_stereo_rgba(gpu, eye_size)?;
        let video_payload = self
            .lossless
            .encode_rgba8(&sbs_rgba, eye_size[0] * 2, eye_size[1])
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        Ok(StereoEncodedOutput {
            codec_tag: CODEC_ZSTD_RGBA8,
            is_keyframe: true,
            eye_width: eye_size[0],
            eye_height: eye_size[1],
            video_payload,
            alpha_payload: Vec::new(),
        })
    }

    fn ensure_alpha_resources(&mut self, gpu: &GpuContext, eye_size: [u32; 2]) {
        if self.alpha_pass.is_none() {
            self.alpha_pass = Some(R8AlphaPackPass::new(gpu));
        }
        if self
            .alpha_ring
            .as_ref()
            .is_some_and(|r| r.eye_size == eye_size)
        {
            return;
        }
        let byte_size = R8AlphaPackPass::byte_size(eye_size[0] * 2, eye_size[1]);
        let storage = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vr-r8-alpha-storage"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let make_staging = |label| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: byte_size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        self.alpha_ring = Some(AlphaStagingRing {
            storage,
            staging: [
                make_staging("vr-r8-alpha-stg-0"),
                make_staging("vr-r8-alpha-stg-1"),
            ],
            byte_size,
            eye_size,
            cursor: 0,
        });
    }

    fn read_stereo_rgba(
        &mut self,
        gpu: &GpuContext,
        eye_size: [u32; 2],
    ) -> Result<Vec<u8>, RenderError> {
        self.ensure_rgba_ring(gpu, eye_size);
        let ring = self.rgba_ring.as_mut().unwrap();
        let slot = ring.cursor;
        ring.cursor = 1 - ring.cursor;
        let bpr = ring.bytes_per_row;
        let eye_bytes = u64::from(bpr) * u64::from(eye_size[1]);
        let ext = wgpu::Extent3d {
            width: eye_size[0],
            height: eye_size[1],
            depth_or_array_layers: 1,
        };

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("vr-rgba-readback"),
            });
        encoder.copy_texture_to_buffer(
            self.left_target.color_texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &ring.staging[slot],
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(eye_size[1]),
                },
            },
            ext,
        );
        encoder.copy_texture_to_buffer(
            self.right_target.color_texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &ring.staging[slot],
                layout: wgpu::TexelCopyBufferLayout {
                    offset: eye_bytes,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(eye_size[1]),
                },
            },
            ext,
        );
        gpu.queue.submit(Some(encoder.finish()));

        let raw = read_staging_buffer(gpu, &ring.staging[slot], (eye_bytes * 2) as usize)?;
        let ew = eye_size[0] as usize;
        let eh = eye_size[1] as usize;
        let bpr_us = bpr as usize;
        let eye_off = eye_bytes as usize;
        let row_bytes = ew * 4;
        let total_w = ew * 2;
        let mut sbs = vec![0u8; total_w * eh * 4];

        for y in 0..eh {
            let l_src = &raw[y * bpr_us..y * bpr_us + row_bytes];
            let r_src = &raw[eye_off + y * bpr_us..eye_off + y * bpr_us + row_bytes];
            let dst_row = y * total_w * 4;
            sbs[dst_row..dst_row + row_bytes].copy_from_slice(l_src);
            sbs[dst_row + row_bytes..dst_row + row_bytes * 2].copy_from_slice(r_src);
        }
        Ok(sbs)
    }
}
