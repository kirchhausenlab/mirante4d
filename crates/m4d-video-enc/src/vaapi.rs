#![allow(unsafe_code)]

use crate::vaapi_ffi::*;
use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VUI_COLOUR_PRIMARIES_BT709,
    VUI_MATRIX_BT709, VUI_TRANSFER_BT709, VUI_VIDEO_FULL_RANGE_FLAG, VideoCodec, VideoEncoder,
};
use libloading::Library;
use std::ffi::{CStr, c_int, c_uint, c_void};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::ptr;

struct VaApiFns {
    _libva: Library,
    _libva_drm: Library,
    get_display_drm: FnVaGetDisplayDrm,
    initialize: FnVaInitialize,
    terminate: FnVaTerminate,
    query_config_entrypoints: FnVaQueryConfigEntrypoints,
    max_num_entrypoints: FnVaMaxNumEntrypoints,
    get_config_attributes: FnVaGetConfigAttributes,
    create_config: FnVaCreateConfig,
    destroy_config: FnVaDestroyConfig,
    create_surfaces: FnVaCreateSurfaces,
    destroy_surfaces: FnVaDestroySurfaces,
    create_context: FnVaCreateContext,
    destroy_context: FnVaDestroyContext,
    create_buffer: FnVaCreateBuffer,
    destroy_buffer: FnVaDestroyBuffer,
    map_buffer: FnVaMapBuffer,
    unmap_buffer: FnVaUnmapBuffer,
    derive_image: FnVaDeriveImage,
    create_image: FnVaCreateImage,
    put_image: FnVaPutImage,
    destroy_image: FnVaDestroyImage,
    begin_picture: FnVaBeginPicture,
    render_picture: FnVaRenderPicture,
    end_picture: FnVaEndPicture,
    sync_surface: FnVaSyncSurface,
    error_str: Option<FnVaErrorStr>,
}

impl VaApiFns {
    fn load() -> Result<Self, EncoderError> {
        let libva = unsafe { Library::new("libva.so.2") }
            .map_err(|e| EncoderError::LibraryNotFound(format!("libva.so.2: {e}")))?;
        let libva_drm = unsafe { Library::new("libva-drm.so.2") }
            .map_err(|e| EncoderError::LibraryNotFound(format!("libva-drm.so.2: {e}")))?;
        macro_rules! sym {
            ($lib:expr, $ty:ty, $name:literal) => {
                *$lib
                    .get::<$ty>($name)
                    .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?
            };
        }
        unsafe {
            Ok(Self {
                get_display_drm: sym!(libva_drm, FnVaGetDisplayDrm, b"vaGetDisplayDRM\0"),
                initialize: sym!(libva, FnVaInitialize, b"vaInitialize\0"),
                terminate: sym!(libva, FnVaTerminate, b"vaTerminate\0"),
                query_config_entrypoints: sym!(
                    libva,
                    FnVaQueryConfigEntrypoints,
                    b"vaQueryConfigEntrypoints\0"
                ),
                max_num_entrypoints: sym!(libva, FnVaMaxNumEntrypoints, b"vaMaxNumEntrypoints\0"),
                get_config_attributes: sym!(
                    libva,
                    FnVaGetConfigAttributes,
                    b"vaGetConfigAttributes\0"
                ),
                create_config: sym!(libva, FnVaCreateConfig, b"vaCreateConfig\0"),
                destroy_config: sym!(libva, FnVaDestroyConfig, b"vaDestroyConfig\0"),
                create_surfaces: sym!(libva, FnVaCreateSurfaces, b"vaCreateSurfaces\0"),
                destroy_surfaces: sym!(libva, FnVaDestroySurfaces, b"vaDestroySurfaces\0"),
                create_context: sym!(libva, FnVaCreateContext, b"vaCreateContext\0"),
                destroy_context: sym!(libva, FnVaDestroyContext, b"vaDestroyContext\0"),
                create_buffer: sym!(libva, FnVaCreateBuffer, b"vaCreateBuffer\0"),
                destroy_buffer: sym!(libva, FnVaDestroyBuffer, b"vaDestroyBuffer\0"),
                map_buffer: sym!(libva, FnVaMapBuffer, b"vaMapBuffer\0"),
                unmap_buffer: sym!(libva, FnVaUnmapBuffer, b"vaUnmapBuffer\0"),
                derive_image: sym!(libva, FnVaDeriveImage, b"vaDeriveImage\0"),
                create_image: sym!(libva, FnVaCreateImage, b"vaCreateImage\0"),
                put_image: sym!(libva, FnVaPutImage, b"vaPutImage\0"),
                destroy_image: sym!(libva, FnVaDestroyImage, b"vaDestroyImage\0"),
                begin_picture: sym!(libva, FnVaBeginPicture, b"vaBeginPicture\0"),
                render_picture: sym!(libva, FnVaRenderPicture, b"vaRenderPicture\0"),
                end_picture: sym!(libva, FnVaEndPicture, b"vaEndPicture\0"),
                sync_surface: sym!(libva, FnVaSyncSurface, b"vaSyncSurface\0"),
                error_str: libva.get::<FnVaErrorStr>(b"vaErrorStr\0").ok().map(|f| *f),
                _libva: libva,
                _libva_drm: libva_drm,
            })
        }
    }

    fn status_string(&self, st: VaStatus) -> String {
        if let Some(f) = self.error_str {
            let p = unsafe { f(st) };
            if !p.is_null()
                && let Ok(s) = unsafe { CStr::from_ptr(p) }.to_str()
            {
                return format!("{s} ({st})");
            }
        }
        format!("VAStatus({st})")
    }
}

fn open_va_encode_display(
    fns: &VaApiFns,
    codec: VideoCodec,
) -> Result<(File, VaDisplay, c_int, c_int), EncoderError> {
    let profiles: &[c_int] = match codec {
        VideoCodec::H264 => &[VA_PROFILE_H264_HIGH, VA_PROFILE_H264_MAIN],
        VideoCodec::Hevc => &[VA_PROFILE_HEVC_MAIN],
        VideoCodec::LosslessZstd => {
            return Err(EncoderError::InvalidConfig(
                "VA-API does not encode LosslessZstd".to_string(),
            ));
        }
    };

    for idx in 128..136u32 {
        let path = format!("/dev/dri/renderD{idx}");
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        let dpy = unsafe { (fns.get_display_drm)(file.as_raw_fd()) };
        if dpy.is_null() {
            continue;
        }
        let (mut major, mut minor) = (0, 0);
        if unsafe { (fns.initialize)(dpy, &mut major, &mut minor) } != VA_STATUS_SUCCESS {
            unsafe { (fns.terminate)(dpy) };
            continue;
        }
        let max_ep = unsafe { (fns.max_num_entrypoints)(dpy) }.max(1) as usize;
        let mut eps = vec![0 as c_int; max_ep];
        for &profile in profiles {
            let mut count = 0;
            let qst = unsafe {
                (fns.query_config_entrypoints)(dpy, profile, eps.as_mut_ptr(), &mut count)
            };
            if qst != VA_STATUS_SUCCESS || count <= 0 {
                continue;
            }
            let slice = &eps[..(count as usize).min(max_ep)];
            let chosen = if slice.contains(&VA_ENTRYPOINT_ENC_SLICE_LP) {
                Some(VA_ENTRYPOINT_ENC_SLICE_LP)
            } else if slice.contains(&VA_ENTRYPOINT_ENC_SLICE) {
                Some(VA_ENTRYPOINT_ENC_SLICE)
            } else {
                None
            };
            if let Some(ep) = chosen {
                return Ok((file, dpy, profile, ep));
            }
        }
        unsafe { (fns.terminate)(dpy) };
    }

    Err(EncoderError::UnsupportedDevice(
        "no DRM render node with VA-API hardware video encode support found".to_string(),
    ))
}

pub fn probe_vaapi_available() -> bool {
    let Ok(fns) = VaApiFns::load() else {
        return false;
    };
    if let Ok((_file, dpy, _prof, _ep)) = open_va_encode_display(&fns, VideoCodec::H264) {
        unsafe { (fns.terminate)(dpy) };
        return true;
    }
    false
}

struct BitWriter {
    bytes: Vec<u8>,
    cur: u8,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(64),
            cur: 0,
            bits: 0,
        }
    }

    fn put_bits(&mut self, val: u32, count: u8) {
        for i in (0..count).rev() {
            self.cur = (self.cur << 1) | (((val >> i) & 1) as u8);
            self.bits += 1;
            if self.bits == 8 {
                self.bytes.push(self.cur);
                self.cur = 0;
                self.bits = 0;
            }
        }
    }

    fn put_ue(&mut self, val: u32) {
        let code = val + 1;
        let leading = 31 - code.leading_zeros();
        self.put_bits(0, leading as u8);
        self.put_bits(code, (leading + 1) as u8);
    }

    fn put_se(&mut self, val: i32) {
        let mapped = if val <= 0 {
            (-2 * val) as u32
        } else {
            (2 * val - 1) as u32
        };
        self.put_ue(mapped);
    }

    fn finish_annex_b(mut self, nal_header: u8) -> Vec<u8> {
        self.put_bits(1, 1);
        if self.bits > 0 {
            self.put_bits(0, 8 - self.bits);
        }
        let mut out = Vec::with_capacity(self.bytes.len() + 8);
        out.extend_from_slice(&[0, 0, 0, 1, nal_header]);
        let mut zeros = 0u8;
        for b in self.bytes {
            if zeros == 2 && b <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(b);
            zeros = if b == 0 { zeros.saturating_add(1) } else { 0 };
        }
        out
    }
}

fn build_h264_sps_nal(profile_idc: u8, width: u32, height: u32, fps: u32) -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.put_bits(u32::from(profile_idc), 8);
    bw.put_bits(0, 8);
    bw.put_bits(52, 8);
    bw.put_ue(0);
    if profile_idc == 100 {
        bw.put_ue(1);
        bw.put_ue(0);
        bw.put_ue(0);
        bw.put_bits(0, 1);
        bw.put_bits(0, 1);
    }
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_ue(1);
    bw.put_bits(0, 1);
    bw.put_ue((width / 16).saturating_sub(1));
    bw.put_ue((height / 16).saturating_sub(1));
    bw.put_bits(1, 1);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.put_bits(1, 1);
    bw.put_bits(5, 3);
    bw.put_bits(u32::from(VUI_VIDEO_FULL_RANGE_FLAG), 1);
    bw.put_bits(1, 1);
    bw.put_bits(u32::from(VUI_COLOUR_PRIMARIES_BT709), 8);
    bw.put_bits(u32::from(VUI_TRANSFER_BT709), 8);
    bw.put_bits(u32::from(VUI_MATRIX_BT709), 8);
    bw.put_bits(0, 1);
    bw.put_bits(1, 1);
    bw.put_bits(1, 32);
    bw.put_bits(fps.saturating_mul(2), 32);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.finish_annex_b(0x67)
}

fn build_h264_pps_nal() -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_bits(0, 1);
    bw.put_bits(0, 2);
    bw.put_se(-2);
    bw.put_se(-2);
    bw.put_se(0);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.finish_annex_b(0x68)
}

pub struct VaApiEncoder {
    fns: VaApiFns,
    _drm_file: File,
    display: VaDisplay,
    config_id: VaConfigId,
    context_id: VaContextId,
    surfaces: [VaSurfaceId; 3],
    coded_buf: VaBufferId,
    profile_idc: u8,
    packed_headers: c_uint,
    config: EncoderConfig,
    gop_frame_num: u16,
    prev_frame_num: u16,
    prev_poc: c_int,
    idr_pic_id: u16,
    pending_idr: bool,
    ref_slot: usize,
}

unsafe impl Send for VaApiEncoder {}

impl VaApiEncoder {
    pub fn new(config: EncoderConfig) -> Result<Self, EncoderError> {
        config.validate()?;
        if config.codec != VideoCodec::H264 {
            return Err(EncoderError::UnsupportedDevice(
                "VA-API encoder currently exposes H.264 low-latency profile".to_string(),
            ));
        }
        let fns = VaApiFns::load()?;
        let (drm_file, display, profile, entrypoint) = open_va_encode_display(&fns, config.codec)?;
        let profile_idc = if profile == VA_PROFILE_H264_HIGH {
            100
        } else {
            77
        };

        let mut query_attribs = [
            VaConfigAttrib {
                attrib_type: VA_CONFIG_ATTRIB_RT_FORMAT,
                value: 0,
            },
            VaConfigAttrib {
                attrib_type: VA_CONFIG_ATTRIB_RATE_CONTROL,
                value: 0,
            },
            VaConfigAttrib {
                attrib_type: VA_CONFIG_ATTRIB_ENC_PACKED_HEADERS,
                value: 0,
            },
        ];
        let st = unsafe {
            (fns.get_config_attributes)(
                display,
                profile,
                entrypoint,
                query_attribs.as_mut_ptr(),
                query_attribs.len() as c_int,
            )
        };
        if st != VA_STATUS_SUCCESS {
            unsafe { (fns.terminate)(display) };
            return Err(EncoderError::UnsupportedDevice(format!(
                "vaGetConfigAttributes failed: {}",
                fns.status_string(st)
            )));
        }

        let rc_mode = if (query_attribs[1].value & VA_RC_CBR) != 0 {
            VA_RC_CBR
        } else {
            VA_RC_CQP
        };
        let packed_headers =
            query_attribs[2].value & (VA_ENC_PACKED_HEADER_SEQUENCE | VA_ENC_PACKED_HEADER_PICTURE);
        let mut create_attribs = vec![
            VaConfigAttrib {
                attrib_type: VA_CONFIG_ATTRIB_RT_FORMAT,
                value: VA_RT_FORMAT_YUV420,
            },
            VaConfigAttrib {
                attrib_type: VA_CONFIG_ATTRIB_RATE_CONTROL,
                value: rc_mode,
            },
        ];
        if packed_headers != 0 {
            create_attribs.push(VaConfigAttrib {
                attrib_type: VA_CONFIG_ATTRIB_ENC_PACKED_HEADERS,
                value: packed_headers,
            });
        }

        let mut config_id = VA_INVALID_ID;
        let st = unsafe {
            (fns.create_config)(
                display,
                profile,
                entrypoint,
                create_attribs.as_mut_ptr(),
                create_attribs.len() as c_int,
                &mut config_id,
            )
        };
        if st != VA_STATUS_SUCCESS {
            unsafe { (fns.terminate)(display) };
            return Err(EncoderError::UnsupportedDevice(format!(
                "vaCreateConfig failed: {}",
                fns.status_string(st)
            )));
        }

        let mut surfaces = [VA_INVALID_ID; 3];
        let st = unsafe {
            (fns.create_surfaces)(
                display,
                VA_RT_FORMAT_YUV420,
                config.width,
                config.height,
                surfaces.as_mut_ptr(),
                surfaces.len() as c_uint,
                ptr::null_mut(),
                0,
            )
        };
        if st != VA_STATUS_SUCCESS {
            unsafe {
                (fns.destroy_config)(display, config_id);
                (fns.terminate)(display);
            }
            return Err(EncoderError::EncodeFailed(format!(
                "vaCreateSurfaces failed: {}",
                fns.status_string(st)
            )));
        }

        let mut context_id = VA_INVALID_ID;
        let st = unsafe {
            (fns.create_context)(
                display,
                config_id,
                config.width as c_int,
                config.height as c_int,
                VA_PROGRESSIVE,
                surfaces.as_mut_ptr(),
                surfaces.len() as c_int,
                &mut context_id,
            )
        };
        if st != VA_STATUS_SUCCESS {
            unsafe {
                (fns.destroy_surfaces)(display, surfaces.as_mut_ptr(), surfaces.len() as c_int);
                (fns.destroy_config)(display, config_id);
                (fns.terminate)(display);
            }
            return Err(EncoderError::EncodeFailed(format!(
                "vaCreateContext failed: {}",
                fns.status_string(st)
            )));
        }

        let coded_size = (config.width * config.height * 3 / 2).max(256 * 1024);
        let mut coded_buf = VA_INVALID_ID;
        let st = unsafe {
            (fns.create_buffer)(
                display,
                context_id,
                VA_ENC_CODED_BUFFER_TYPE,
                coded_size,
                1,
                ptr::null_mut(),
                &mut coded_buf,
            )
        };
        if st != VA_STATUS_SUCCESS {
            unsafe {
                (fns.destroy_context)(display, context_id);
                (fns.destroy_surfaces)(display, surfaces.as_mut_ptr(), surfaces.len() as c_int);
                (fns.destroy_config)(display, config_id);
                (fns.terminate)(display);
            }
            return Err(EncoderError::EncodeFailed(format!(
                "vaCreateBuffer(coded) failed: {}",
                fns.status_string(st)
            )));
        }

        Ok(Self {
            fns,
            _drm_file: drm_file,
            display,
            config_id,
            context_id,
            surfaces,
            coded_buf,
            profile_idc,
            packed_headers,
            config,
            gop_frame_num: 0,
            prev_frame_num: 0,
            prev_poc: 0,
            idr_pic_id: 0,
            pending_idr: true,
            ref_slot: 0,
        })
    }

    fn upload_nv12(&self, surface: VaSurfaceId, nv12: &[u8]) -> Result<(), EncoderError> {
        let w = self.config.width as usize;
        let h = self.config.height as usize;
        if nv12.len() < w * h * 3 / 2 {
            return Err(EncoderError::InvalidConfig(
                "nv12 buffer smaller than width*height*3/2".to_string(),
            ));
        }
        let mut img = VaImage::default();
        let mut used_put_image = false;
        let derived = unsafe { (self.fns.derive_image)(self.display, surface, &mut img) };
        if derived != VA_STATUS_SUCCESS || img.format.fourcc != VA_FOURCC_NV12 {
            if derived == VA_STATUS_SUCCESS {
                unsafe { (self.fns.destroy_image)(self.display, img.image_id) };
            }
            let mut fmt = VaImageFormat {
                fourcc: VA_FOURCC_NV12,
                byte_order: 1,
                bits_per_pixel: 12,
                ..Default::default()
            };
            let st = unsafe {
                (self.fns.create_image)(self.display, &mut fmt, w as c_int, h as c_int, &mut img)
            };
            if st != VA_STATUS_SUCCESS {
                return Err(EncoderError::EncodeFailed(format!(
                    "vaCreateImage(NV12) failed: {}",
                    self.fns.status_string(st)
                )));
            }
            used_put_image = true;
        }

        let mut raw_ptr: *mut c_void = ptr::null_mut();
        let st = unsafe { (self.fns.map_buffer)(self.display, img.buf, &mut raw_ptr) };
        if st != VA_STATUS_SUCCESS {
            unsafe { (self.fns.destroy_image)(self.display, img.image_id) };
            return Err(EncoderError::EncodeFailed(format!(
                "vaMapBuffer(image) failed: {}",
                self.fns.status_string(st)
            )));
        }

        unsafe {
            let dst_base = raw_ptr as *mut u8;
            let (y_pitch, y_off) = (img.pitches[0] as usize, img.offsets[0] as usize);
            for row in 0..h {
                ptr::copy_nonoverlapping(
                    nv12.as_ptr().add(row * w),
                    dst_base.add(y_off + row * y_pitch),
                    w,
                );
            }
            let (uv_pitch, uv_off) = (img.pitches[1] as usize, img.offsets[1] as usize);
            let uv_src = nv12.as_ptr().add(w * h);
            for row in 0..(h / 2) {
                ptr::copy_nonoverlapping(
                    uv_src.add(row * w),
                    dst_base.add(uv_off + row * uv_pitch),
                    w,
                );
            }
            (self.fns.unmap_buffer)(self.display, img.buf);
            if used_put_image {
                let put_st = (self.fns.put_image)(
                    self.display,
                    surface,
                    img.image_id,
                    0,
                    0,
                    w as c_uint,
                    h as c_uint,
                    0,
                    0,
                    w as c_uint,
                    h as c_uint,
                );
                (self.fns.destroy_image)(self.display, img.image_id);
                if put_st != VA_STATUS_SUCCESS {
                    return Err(EncoderError::EncodeFailed(format!(
                        "vaPutImage failed: {}",
                        self.fns.status_string(put_st)
                    )));
                }
            } else {
                (self.fns.destroy_image)(self.display, img.image_id);
            }
        }
        Ok(())
    }

    fn create_param_buffer<T>(&self, buf_type: c_int, val: &T) -> Result<VaBufferId, EncoderError> {
        let mut id = VA_INVALID_ID;
        let st = unsafe {
            (self.fns.create_buffer)(
                self.display,
                self.context_id,
                buf_type,
                std::mem::size_of::<T>() as c_uint,
                1,
                (val as *const T) as *mut c_void,
                &mut id,
            )
        };
        if st != VA_STATUS_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "vaCreateBuffer({buf_type}) failed: {}",
                self.fns.status_string(st)
            )));
        }
        Ok(id)
    }

    fn push_packed_header(
        &self,
        bufs: &mut Vec<VaBufferId>,
        header_type: c_uint,
        bytes: &[u8],
    ) -> Result<(), EncoderError> {
        let param = VaEncPackedHeaderParamBuffer {
            header_type,
            bit_length: (bytes.len() as c_uint) * 8,
            has_emulation_bytes: 1,
            va_reserved: [0; 4],
        };
        bufs.push(self.create_param_buffer(VA_ENC_PACKED_HEADER_PARAMETER_BUFFER_TYPE, &param)?);
        let mut data_id = VA_INVALID_ID;
        let st = unsafe {
            (self.fns.create_buffer)(
                self.display,
                self.context_id,
                VA_ENC_PACKED_HEADER_DATA_BUFFER_TYPE,
                bytes.len() as c_uint,
                1,
                bytes.as_ptr() as *mut c_void,
                &mut data_id,
            )
        };
        if st != VA_STATUS_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "vaCreateBuffer(packed-data) failed: {}",
                self.fns.status_string(st)
            )));
        }
        bufs.push(data_id);
        Ok(())
    }
}

impl Drop for VaApiEncoder {
    fn drop(&mut self) {
        unsafe {
            if self.coded_buf != VA_INVALID_ID {
                (self.fns.destroy_buffer)(self.display, self.coded_buf);
            }
            if self.context_id != VA_INVALID_ID {
                (self.fns.destroy_context)(self.display, self.context_id);
            }
            (self.fns.destroy_surfaces)(
                self.display,
                self.surfaces.as_mut_ptr(),
                self.surfaces.len() as c_int,
            );
            if self.config_id != VA_INVALID_ID {
                (self.fns.destroy_config)(self.display, self.config_id);
            }
            if !self.display.is_null() {
                (self.fns.terminate)(self.display);
            }
        }
    }
}

impl VideoEncoder for VaApiEncoder {
    fn backend(&self) -> EncoderBackendKind {
        EncoderBackendKind::VaApi
    }

    fn codec(&self) -> VideoCodec {
        self.config.codec
    }

    fn encode_nv12(&mut self, nv12: &[u8], force_idr: bool) -> Result<EncodedPacket, EncoderError> {
        let is_idr = force_idr || self.pending_idr;
        let input_surface = self.surfaces[0];
        let curr_recon = self.surfaces[1 + self.ref_slot];
        let prev_recon = self.surfaces[1 + (1 - self.ref_slot)];

        self.upload_nv12(input_surface, nv12)?;

        let mb_w = (self.config.width / 16) as u16;
        let mb_h = (self.config.height / 16) as u16;
        let frame_num = if is_idr { 0 } else { self.gop_frame_num % 16 };
        let poc = (c_int::from(frame_num % 8)) * 2;

        let mut bufs: Vec<VaBufferId> = Vec::with_capacity(9);
        if is_idr {
            let intra = self.config.fps.saturating_mul(10).max(60);
            let seq = VaEncSeqParamH264 {
                level_idc: 52,
                intra_period: intra,
                intra_idr_period: intra,
                ip_period: 1,
                bits_per_second: self.config.bitrate_bps,
                max_num_ref_frames: 1,
                picture_width_in_mbs: mb_w,
                picture_height_in_mbs: mb_h,
                seq_fields: 1 | (1 << 2) | (2 << 4),
                vui_parameters_present_flag: 1,
                vui_fields: (1 << 1) | (1 << 4),
                num_units_in_tick: 1,
                time_scale: self.config.fps.saturating_mul(2),
                ..Default::default()
            };
            bufs.push(self.create_param_buffer(VA_ENC_SEQUENCE_PARAMETER_BUFFER_TYPE, &seq)?);
            if (self.packed_headers & VA_ENC_PACKED_HEADER_SEQUENCE) != 0 {
                let sps = build_h264_sps_nal(
                    self.profile_idc,
                    self.config.width,
                    self.config.height,
                    self.config.fps,
                );
                self.push_packed_header(&mut bufs, VA_ENC_PACKED_HEADER_SEQUENCE, &sps)?;
            }
            if (self.packed_headers & VA_ENC_PACKED_HEADER_PICTURE) != 0 {
                let pps = build_h264_pps_nal();
                self.push_packed_header(&mut bufs, VA_ENC_PACKED_HEADER_PICTURE, &pps)?;
            }
            let rc = VaEncMiscRateControl {
                misc_type: VA_ENC_MISC_PARAMETER_TYPE_RATE_CONTROL,
                bits_per_second: self.config.bitrate_bps,
                target_percentage: 95,
                window_size: 500,
                initial_qp: 24,
                min_qp: 12,
                max_qp: 42,
                ..Default::default()
            };
            bufs.push(self.create_param_buffer(VA_ENC_MISC_PARAMETER_BUFFER_TYPE, &rc)?);
            let fr = VaEncMiscFrameRate {
                misc_type: VA_ENC_MISC_PARAMETER_TYPE_FRAMERATE,
                framerate: self.config.fps,
                ..Default::default()
            };
            bufs.push(self.create_param_buffer(VA_ENC_MISC_PARAMETER_BUFFER_TYPE, &fr)?);
        }

        let mut pic = VaEncPicParamH264 {
            curr_pic: VaPictureH264 {
                picture_id: curr_recon,
                frame_idx: c_uint::from(frame_num),
                flags: 0,
                top_field_order_cnt: poc,
                bottom_field_order_cnt: poc,
                va_reserved: [0; 4],
            },
            coded_buf: self.coded_buf,
            frame_num,
            pic_init_qp: 24,
            pic_fields: u32::from(is_idr) | (1 << 1) | (1 << 2) | (1 << 4),
            ..Default::default()
        };
        if !is_idr {
            pic.reference_frames[0] = VaPictureH264 {
                picture_id: prev_recon,
                frame_idx: c_uint::from(self.prev_frame_num),
                flags: 0x0000_0008,
                top_field_order_cnt: self.prev_poc,
                bottom_field_order_cnt: self.prev_poc,
                va_reserved: [0; 4],
            };
        }
        bufs.push(self.create_param_buffer(VA_ENC_PICTURE_PARAMETER_BUFFER_TYPE, &pic)?);

        let mut slice = VaEncSliceParamH264 {
            macroblock_address: 0,
            num_macroblocks: c_uint::from(mb_w) * c_uint::from(mb_h),
            slice_type: if is_idr { 2 } else { 0 },
            idr_pic_id: self.idr_pic_id,
            pic_order_cnt_lsb: (poc as u16) & 0x000F,
            ..Default::default()
        };
        if !is_idr {
            slice.ref_pic_list0[0] = pic.reference_frames[0];
        }
        bufs.push(self.create_param_buffer(VA_ENC_SLICE_PARAMETER_BUFFER_TYPE, &slice)?);

        let exec_res = (|| -> Result<Vec<u8>, EncoderError> {
            let st =
                unsafe { (self.fns.begin_picture)(self.display, self.context_id, input_surface) };
            if st != VA_STATUS_SUCCESS {
                return Err(EncoderError::EncodeFailed(format!(
                    "vaBeginPicture failed: {}",
                    self.fns.status_string(st)
                )));
            }
            let st = unsafe {
                (self.fns.render_picture)(
                    self.display,
                    self.context_id,
                    bufs.as_mut_ptr(),
                    bufs.len() as c_int,
                )
            };
            if st != VA_STATUS_SUCCESS {
                return Err(EncoderError::EncodeFailed(format!(
                    "vaRenderPicture failed: {}",
                    self.fns.status_string(st)
                )));
            }
            let st = unsafe { (self.fns.end_picture)(self.display, self.context_id) };
            if st != VA_STATUS_SUCCESS {
                return Err(EncoderError::EncodeFailed(format!(
                    "vaEndPicture failed: {}",
                    self.fns.status_string(st)
                )));
            }
            let st = unsafe { (self.fns.sync_surface)(self.display, input_surface) };
            if st != VA_STATUS_SUCCESS {
                return Err(EncoderError::EncodeFailed(format!(
                    "vaSyncSurface failed: {}",
                    self.fns.status_string(st)
                )));
            }
            let mut seg_ptr: *mut c_void = ptr::null_mut();
            let st = unsafe { (self.fns.map_buffer)(self.display, self.coded_buf, &mut seg_ptr) };
            if st != VA_STATUS_SUCCESS {
                return Err(EncoderError::EncodeFailed(format!(
                    "vaMapBuffer(coded) failed: {}",
                    self.fns.status_string(st)
                )));
            }
            let mut out = Vec::new();
            let mut cur = seg_ptr as *const VaCodedBufferSegment;
            while !cur.is_null() {
                unsafe {
                    let seg = &*cur;
                    if !seg.buf.is_null() && seg.size > 0 {
                        out.extend_from_slice(std::slice::from_raw_parts(
                            seg.buf as *const u8,
                            seg.size as usize,
                        ));
                    }
                    cur = seg.next;
                }
            }
            unsafe { (self.fns.unmap_buffer)(self.display, self.coded_buf) };
            Ok(out)
        })();

        for id in bufs {
            unsafe { (self.fns.destroy_buffer)(self.display, id) };
        }

        let data = exec_res?;
        if is_idr {
            self.idr_pic_id = self.idr_pic_id.wrapping_add(1);
            self.pending_idr = false;
            self.gop_frame_num = 1;
        } else {
            self.gop_frame_num = (frame_num + 1) % 16;
        }
        self.prev_frame_num = frame_num;
        self.prev_poc = poc;
        self.ref_slot = 1 - self.ref_slot;
        Ok(EncodedPacket {
            data,
            is_keyframe: is_idr,
            codec: self.config.codec,
            backend: EncoderBackendKind::VaApi,
        })
    }

    fn reconfigure(&mut self, config: EncoderConfig) -> Result<(), EncoderError> {
        let replacement = Self::new(config)?;
        *self = replacement;
        Ok(())
    }

    fn force_idr(&mut self) {
        self.pending_idr = true;
    }
}
