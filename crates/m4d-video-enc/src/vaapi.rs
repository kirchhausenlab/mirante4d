#![allow(unsafe_code)]

use crate::vaapi_ffi::*;
use crate::vaapi_h264::{H264GopState, build_h264_pps_nal, build_h264_sps_nal};
use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VideoCodec, VideoEncoder,
    annex_b_contains_idr,
};
use std::ffi::{c_int, c_uint, c_void};
use std::fs::File;
use std::ptr;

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
    gop: H264GopState,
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
            gop: H264GopState::new(),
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

        let (y_pitch, y_off) = (img.pitches[0] as usize, img.offsets[0] as usize);
        let (uv_pitch, uv_off) = (img.pitches[1] as usize, img.offsets[1] as usize);
        if raw_ptr.is_null() || y_pitch < w || uv_pitch < w {
            unsafe {
                (self.fns.unmap_buffer)(self.display, img.buf);
                (self.fns.destroy_image)(self.display, img.image_id);
            }
            return Err(EncoderError::EncodeFailed(
                "VA image buffer returned null pointer or invalid plane pitch".to_string(),
            ));
        }

        unsafe {
            let dst_base = raw_ptr as *mut u8;
            for row in 0..h {
                ptr::copy_nonoverlapping(
                    nv12.as_ptr().add(row * w),
                    dst_base.add(y_off + row * y_pitch),
                    w,
                );
            }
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
        if st != VA_STATUS_SUCCESS || id == VA_INVALID_ID {
            return Err(EncoderError::EncodeFailed(format!(
                "vaCreateBuffer({buf_type}) failed: {}",
                self.fns.status_string(st)
            )));
        }
        Ok(id)
    }

    fn push_packed_header(
        &self,
        bufs: &mut VaBufferList<'_>,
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
        if st != VA_STATUS_SUCCESS || data_id == VA_INVALID_ID {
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
        if force_idr {
            self.gop.force_idr();
        }
        let pic_state = self.gop.prepare_picture(force_idr);
        let is_idr = pic_state.is_idr;
        let input_surface = self.surfaces[0];
        let curr_recon = self.surfaces[1 + self.ref_slot];
        let prev_recon = self.surfaces[1 + (1 - self.ref_slot)];

        self.upload_nv12(input_surface, nv12)?;

        let mb_w = (self.config.width / 16) as u16;
        let mb_h = (self.config.height / 16) as u16;

        let mut bufs = VaBufferList::new(&self.fns, self.display, 9);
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
                seq_fields: 1 | (1 << 2) | (1 << 5),
                vui_parameters_present_flag: 1,
                vui_fields: (1 << 1) | (1 << 13),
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
                framerate: self.config.fps.min(u16::MAX as u32),
                ..Default::default()
            };
            bufs.push(self.create_param_buffer(VA_ENC_MISC_PARAMETER_BUFFER_TYPE, &fr)?);
        }

        let mut pic = VaEncPicParamH264 {
            curr_pic: VaPictureH264 {
                picture_id: curr_recon,
                frame_idx: c_uint::from(pic_state.frame_num),
                flags: 0,
                top_field_order_cnt: pic_state.poc,
                bottom_field_order_cnt: pic_state.poc,
                va_reserved: [0; 4],
            },
            coded_buf: self.coded_buf,
            frame_num: pic_state.frame_num,
            pic_init_qp: 24,
            pic_fields: u32::from(is_idr) | (1 << 1) | (1 << 3) | (1 << 9),
            ..Default::default()
        };
        if !is_idr {
            pic.reference_frames[0] = VaPictureH264 {
                picture_id: prev_recon,
                frame_idx: c_uint::from(pic_state.prev_frame_num),
                flags: 0x0000_0008,
                top_field_order_cnt: pic_state.prev_poc,
                bottom_field_order_cnt: pic_state.prev_poc,
                va_reserved: [0; 4],
            };
        }
        bufs.push(self.create_param_buffer(VA_ENC_PICTURE_PARAMETER_BUFFER_TYPE, &pic)?);

        let mut slice = VaEncSliceParamH264 {
            macroblock_address: 0,
            num_macroblocks: c_uint::from(mb_w) * c_uint::from(mb_h),
            slice_type: if is_idr { 2 } else { 0 },
            idr_pic_id: pic_state.idr_pic_id,
            pic_order_cnt_lsb: pic_state.pic_order_cnt_lsb,
            ..Default::default()
        };
        if !is_idr {
            slice.ref_pic_list0[0] = pic.reference_frames[0];
        }
        bufs.push(self.create_param_buffer(VA_ENC_SLICE_PARAMETER_BUFFER_TYPE, &slice)?);

        let pic_guard =
            VaPictureGuard::begin(&self.fns, self.display, self.context_id, input_surface)?;
        let render_st = unsafe {
            (self.fns.render_picture)(
                self.display,
                self.context_id,
                bufs.as_mut_ptr(),
                bufs.len() as c_int,
            )
        };
        if render_st != VA_STATUS_SUCCESS {
            drop(pic_guard);
            self.gop.force_idr();
            return Err(EncoderError::EncodeFailed(format!(
                "vaRenderPicture failed: {}",
                self.fns.status_string(render_st)
            )));
        }
        if let Err(err) = pic_guard.end() {
            self.gop.force_idr();
            return Err(err);
        }

        let sync_st = unsafe { (self.fns.sync_surface)(self.display, input_surface) };
        if sync_st != VA_STATUS_SUCCESS {
            self.gop.force_idr();
            return Err(EncoderError::EncodeFailed(format!(
                "vaSyncSurface failed: {}",
                self.fns.status_string(sync_st)
            )));
        }

        let mut seg_ptr: *mut c_void = ptr::null_mut();
        let map_st = unsafe { (self.fns.map_buffer)(self.display, self.coded_buf, &mut seg_ptr) };
        if map_st != VA_STATUS_SUCCESS {
            self.gop.force_idr();
            return Err(EncoderError::EncodeFailed(format!(
                "vaMapBuffer(coded) failed: {}",
                self.fns.status_string(map_st)
            )));
        }

        let mut data = Vec::new();
        let mut cur = seg_ptr as *const VaCodedBufferSegment;
        while !cur.is_null() {
            unsafe {
                let seg = &*cur;
                if !seg.buf.is_null() && seg.size > 0 {
                    data.extend_from_slice(std::slice::from_raw_parts(
                        seg.buf as *const u8,
                        seg.size as usize,
                    ));
                }
                cur = seg.next;
            }
        }
        unsafe { (self.fns.unmap_buffer)(self.display, self.coded_buf) };
        drop(bufs);

        if data.is_empty() {
            self.gop.force_idr();
            return Err(EncoderError::EncodeFailed(
                "VA-API returned empty bitstream".to_string(),
            ));
        }

        let keyframe = is_idr || annex_b_contains_idr(&data, self.config.codec);
        self.gop.commit_picture(&pic_state);
        self.ref_slot = 1 - self.ref_slot;
        Ok(EncodedPacket {
            data,
            is_keyframe: keyframe,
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
        self.gop.force_idr();
    }
}
