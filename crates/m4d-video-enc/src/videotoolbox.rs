#![allow(unsafe_code)]

use crate::videotoolbox_ffi::{
    CfMutableDictionaryRef, CmSampleBufferRef, CmTime, CvPixelBufferRef, K_CM_TIME_INVALID,
    K_CM_VIDEO_CODEC_H264, K_CM_VIDEO_CODEC_HEVC, K_CV_PIXEL_FORMAT_420F, OsStatus,
    VtCompressionSessionRef, VtFns,
};
use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VideoCodec, VideoEncoder,
    annex_b_contains_idr,
};
use std::ffi::{c_char, c_int, c_void};
use std::ptr;
use std::sync::{Arc, Mutex};

struct CallbackState {
    output: Vec<u8>,
    is_keyframe: bool,
    error: Option<OsStatus>,
}

struct CallbackContext {
    fns: Arc<VtFns>,
    codec: VideoCodec,
    state: Mutex<CallbackState>,
}

unsafe extern "C" fn vt_output_callback(
    output_ref_con: *mut c_void,
    _source_frame_ref_con: *mut c_void,
    status: OsStatus,
    _info_flags: u32,
    sample_buffer: CmSampleBufferRef,
) {
    if output_ref_con.is_null() {
        return;
    }
    let ctx = unsafe { &*(output_ref_con as *const CallbackContext) };
    let record_error = |code: OsStatus| {
        let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        st.output.clear();
        st.is_keyframe = false;
        st.error = Some(code);
    };

    if status != 0 || sample_buffer.is_null() {
        record_error(if status != 0 { status } else { -1 });
        return;
    }
    let fns = &ctx.fns;
    let mut nal_len = 4 as c_int;
    let fmt = unsafe { (fns.cm_get_fmt)(sample_buffer) };
    let mut ps_count = 0usize;
    let mut ps_query_ok = false;
    if !fmt.is_null() {
        ps_query_ok = unsafe {
            match ctx.codec {
                VideoCodec::H264 => {
                    (fns.cm_h264_ps)(
                        fmt,
                        0,
                        ptr::null_mut(),
                        ptr::null_mut(),
                        &mut ps_count,
                        &mut nal_len,
                    ) == 0
                }
                VideoCodec::Hevc => {
                    (fns.cm_hevc_ps)(
                        fmt,
                        0,
                        ptr::null_mut(),
                        ptr::null_mut(),
                        &mut ps_count,
                        &mut nal_len,
                    ) == 0
                }
                VideoCodec::LosslessZstd => false,
            }
        };
        if ps_query_ok && nal_len != 4 {
            record_error(-1);
            return;
        }
    }

    let data_buf = unsafe { (fns.cm_get_data)(sample_buffer) };
    if data_buf.is_null() {
        record_error(-1);
        return;
    }
    let mut at_off = 0usize;
    let mut total = 0usize;
    let mut raw: *mut c_char = ptr::null_mut();
    let ptr_st = unsafe { (fns.cm_block_ptr)(data_buf, 0, &mut at_off, &mut total, &mut raw) };
    if ptr_st != 0 || total == 0 {
        record_error(if ptr_st != 0 { ptr_st } else { -1 });
        return;
    }
    let copied: Vec<u8>;
    let bytes: &[u8] = if at_off >= total && !raw.is_null() {
        unsafe { std::slice::from_raw_parts(raw as *const u8, total) }
    } else {
        let mut buf = vec![0u8; total];
        let copy_st =
            unsafe { (fns.cm_block_copy)(data_buf, 0, total, buf.as_mut_ptr() as *mut c_void) };
        if copy_st != 0 {
            record_error(copy_st);
            return;
        }
        copied = buf;
        &copied
    };

    let mut nals = Vec::with_capacity(bytes.len());
    let mut pos = 0usize;
    let mut key = false;
    let mut nal_count = 0usize;
    while pos + 4 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        pos += 4;
        if pos + len > bytes.len() || len == 0 {
            record_error(-1);
            return;
        }
        let nal = &bytes[pos..pos + len];
        let is_idr = match ctx.codec {
            VideoCodec::H264 => (nal[0] & 0x1F) == 5,
            VideoCodec::Hevc => {
                let ntype = (nal[0] >> 1) & 0x3F;
                ntype == 19 || ntype == 20
            }
            VideoCodec::LosslessZstd => false,
        };
        if is_idr {
            key = true;
        }
        nals.extend_from_slice(&[0, 0, 0, 1]);
        nals.extend_from_slice(nal);
        nal_count += 1;
        pos += len;
    }
    if nal_count == 0 || pos != bytes.len() {
        record_error(-1);
        return;
    }

    let out = if key && ps_query_ok && ps_count > 0 && !fmt.is_null() {
        let mut prefixed = Vec::with_capacity(nals.len() + 128);
        for idx in 0..ps_count {
            let mut ps_ptr: *const u8 = ptr::null();
            let mut ps_len = 0usize;
            let st = unsafe {
                match ctx.codec {
                    VideoCodec::H264 => (fns.cm_h264_ps)(
                        fmt,
                        idx,
                        &mut ps_ptr,
                        &mut ps_len,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    ),
                    VideoCodec::Hevc => (fns.cm_hevc_ps)(
                        fmt,
                        idx,
                        &mut ps_ptr,
                        &mut ps_len,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    ),
                    VideoCodec::LosslessZstd => -1,
                }
            };
            if st == 0 && !ps_ptr.is_null() && ps_len > 0 {
                prefixed.extend_from_slice(&[0, 0, 0, 1]);
                prefixed.extend_from_slice(unsafe { std::slice::from_raw_parts(ps_ptr, ps_len) });
            }
        }
        prefixed.extend_from_slice(&nals);
        prefixed
    } else {
        nals
    };

    let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
    st.output = out;
    st.is_keyframe = key;
    st.error = None;
}

pub fn probe_videotoolbox_available() -> bool {
    VtFns::load().is_ok()
}

pub struct VideoToolboxEncoder {
    fns: Arc<VtFns>,
    cb_ctx: Arc<CallbackContext>,
    cb_raw: *const CallbackContext,
    session: VtCompressionSessionRef,
    config: EncoderConfig,
    frame_index: i64,
    pending_idr: bool,
}

unsafe impl Send for VideoToolboxEncoder {}

impl VideoToolboxEncoder {
    pub fn new(config: EncoderConfig) -> Result<Self, EncoderError> {
        config.validate()?;
        let codec_type = match config.codec {
            VideoCodec::H264 => K_CM_VIDEO_CODEC_H264,
            VideoCodec::Hevc => K_CM_VIDEO_CODEC_HEVC,
            VideoCodec::LosslessZstd => {
                return Err(EncoderError::InvalidConfig(
                    "VideoToolbox does not encode LosslessZstd".to_string(),
                ));
            }
        };
        let fns = Arc::new(VtFns::load()?);
        let cb_ctx = Arc::new(CallbackContext {
            fns: Arc::clone(&fns),
            codec: config.codec,
            state: Mutex::new(CallbackState {
                output: Vec::new(),
                is_keyframe: false,
                error: None,
            }),
        });
        let cb_raw = Arc::into_raw(Arc::clone(&cb_ctx));

        let mut session: VtCompressionSessionRef = ptr::null_mut();
        unsafe {
            let spec = (fns.cf_dict_create_mutable)(
                ptr::null(),
                2,
                fns.cf_dict_key_cbs,
                fns.cf_dict_val_cbs,
            );
            let k_enable = fns.cf_str("EnableHardwareAcceleratedVideoEncoder");
            if !spec.is_null() && !k_enable.is_null() {
                (fns.cf_dict_set_value)(spec, k_enable, fns.cf_bool_true);
            }
            let st = (fns.vt_create)(
                ptr::null(),
                config.width as i32,
                config.height as i32,
                codec_type,
                spec,
                ptr::null(),
                ptr::null(),
                Some(vt_output_callback),
                cb_raw as *mut c_void,
                &mut session,
            );
            if !k_enable.is_null() {
                (fns.cf_release)(k_enable);
            }
            if !spec.is_null() {
                (fns.cf_release)(spec);
            }
            if st != 0 || session.is_null() {
                drop(Arc::from_raw(cb_raw));
                return Err(EncoderError::UnsupportedDevice(format!(
                    "VTCompressionSessionCreate failed ({st})"
                )));
            }
            fns.set_prop_bool(session, "RealTime", true);
            fns.set_prop_bool(session, "AllowFrameReordering", false);
            if let Some(k_open_gop) = fns.vt_allow_open_gop_key {
                fns.set_prop_bool_ref(session, k_open_gop, false);
            }
            fns.set_prop_i32(session, "AverageBitRate", config.bitrate_bps as i32);
            fns.set_prop_i32(session, "ExpectedFrameRate", config.fps as i32);
            fns.set_prop_i32(
                session,
                "MaxKeyFrameInterval",
                config.fps.saturating_mul(10).max(60) as i32,
            );
            fns.set_prop_str(session, "ColorPrimaries", "ITU_R_709_2");
            fns.set_prop_str(session, "TransferFunction", "ITU_R_709_2");
            fns.set_prop_str(session, "YCbCrMatrix", "ITU_R_709_2");
            let prep = (fns.vt_prepare)(session);
            if prep != 0 {
                (fns.vt_complete_frames)(session, K_CM_TIME_INVALID);
                (fns.vt_invalidate)(session);
                (fns.cf_release)(session);
                drop(Arc::from_raw(cb_raw));
                return Err(EncoderError::EncodeFailed(format!(
                    "VTCompressionSessionPrepareToEncodeFrames failed ({prep})"
                )));
            }
        }

        Ok(Self {
            fns,
            cb_ctx,
            cb_raw,
            session,
            config,
            frame_index: 0,
            pending_idr: true,
        })
    }
}

impl Drop for VideoToolboxEncoder {
    fn drop(&mut self) {
        if !self.session.is_null() {
            unsafe {
                let _ = (self.fns.vt_complete_frames)(self.session, K_CM_TIME_INVALID);
                (self.fns.vt_invalidate)(self.session);
                (self.fns.cf_release)(self.session);
            }
            self.session = ptr::null_mut();
        }
        if !self.cb_raw.is_null() {
            unsafe {
                drop(Arc::from_raw(self.cb_raw));
            }
            self.cb_raw = ptr::null();
        }
    }
}

impl VideoEncoder for VideoToolboxEncoder {
    fn backend(&self) -> EncoderBackendKind {
        EncoderBackendKind::VideoToolbox
    }

    fn codec(&self) -> VideoCodec {
        self.config.codec
    }

    fn encode_nv12(&mut self, nv12: &[u8], force_idr: bool) -> Result<EncodedPacket, EncoderError> {
        if force_idr {
            self.pending_idr = true;
        }
        let w = self.config.width as usize;
        let h = self.config.height as usize;
        if nv12.len() < w * h * 3 / 2 {
            return Err(EncoderError::InvalidConfig(
                "nv12 buffer smaller than width*height*3/2".to_string(),
            ));
        }

        let mut pb: CvPixelBufferRef = ptr::null_mut();
        let st = unsafe {
            (self.fns.cv_pb_create)(
                ptr::null(),
                w,
                h,
                K_CV_PIXEL_FORMAT_420F,
                ptr::null(),
                &mut pb,
            )
        };
        if st != 0 || pb.is_null() {
            return Err(EncoderError::EncodeFailed(format!(
                "CVPixelBufferCreate failed ({st})"
            )));
        }

        let lock_st = unsafe { (self.fns.cv_pb_lock)(pb, 0) };
        if lock_st != 0 {
            unsafe { (self.fns.cf_release)(pb) };
            return Err(EncoderError::EncodeFailed(format!(
                "CVPixelBufferLockBaseAddress failed ({lock_st})"
            )));
        }
        let y_dst = unsafe { (self.fns.cv_pb_plane_ptr)(pb, 0) as *mut u8 };
        let y_stride = unsafe { (self.fns.cv_pb_plane_stride)(pb, 0) };
        let uv_dst = unsafe { (self.fns.cv_pb_plane_ptr)(pb, 1) as *mut u8 };
        let uv_stride = unsafe { (self.fns.cv_pb_plane_stride)(pb, 1) };
        if y_dst.is_null() || uv_dst.is_null() || y_stride < w || uv_stride < w {
            unsafe {
                (self.fns.cv_pb_unlock)(pb, 0);
                (self.fns.cf_release)(pb);
            }
            return Err(EncoderError::EncodeFailed(
                "CVPixelBuffer returned null plane pointer or invalid stride".to_string(),
            ));
        }
        unsafe {
            for row in 0..h {
                ptr::copy_nonoverlapping(nv12.as_ptr().add(row * w), y_dst.add(row * y_stride), w);
            }
            let uv_src = nv12.as_ptr().add(w * h);
            for row in 0..(h / 2) {
                ptr::copy_nonoverlapping(uv_src.add(row * w), uv_dst.add(row * uv_stride), w);
            }
            (self.fns.cv_pb_unlock)(pb, 0);
        }

        let is_idr = force_idr || self.pending_idr || self.frame_index == 0;
        let pts = CmTime {
            value: self.frame_index,
            timescale: self.config.fps as i32,
            flags: 1,
            epoch: 0,
        };
        let dur = CmTime {
            value: 1,
            timescale: self.config.fps as i32,
            flags: 1,
            epoch: 0,
        };
        {
            let mut st = self.cb_ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            st.output.clear();
            st.error = None;
            st.is_keyframe = false;
        }

        let (st1, st2) = unsafe {
            let mut frame_props: CfMutableDictionaryRef = ptr::null_mut();
            if is_idr {
                frame_props = (self.fns.cf_dict_create_mutable)(
                    ptr::null(),
                    1,
                    self.fns.cf_dict_key_cbs,
                    self.fns.cf_dict_val_cbs,
                );
                let key_force = self.fns.vt_force_key_frame_key;
                if !frame_props.is_null() && !key_force.is_null() {
                    (self.fns.cf_dict_set_value)(frame_props, key_force, self.fns.cf_bool_true);
                }
            }
            let st1 = (self.fns.vt_encode_frame)(
                self.session,
                pb,
                pts,
                dur,
                frame_props,
                ptr::null_mut(),
                ptr::null_mut(),
            );
            if !frame_props.is_null() {
                (self.fns.cf_release)(frame_props);
            }
            let st2 = if st1 == 0 {
                (self.fns.vt_complete_frames)(self.session, pts)
            } else {
                0
            };
            (self.fns.cf_release)(pb);
            (st1, st2)
        };

        if st1 == 0 {
            self.frame_index += 1;
        }

        let (cb_err, data, cb_keyframe) = {
            let mut st = self.cb_ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.error, std::mem::take(&mut st.output), st.is_keyframe)
        };

        if st1 != 0 {
            self.pending_idr = true;
            return Err(EncoderError::EncodeFailed(format!(
                "VTCompressionSessionEncodeFrame failed ({st1})"
            )));
        }
        if st2 != 0 {
            self.pending_idr = true;
            return Err(EncoderError::EncodeFailed(format!(
                "VTCompressionSessionCompleteFrames failed ({st2})"
            )));
        }
        if let Some(cb_err) = cb_err {
            self.pending_idr = true;
            return Err(EncoderError::EncodeFailed(format!(
                "VideoToolbox output callback failed ({cb_err})"
            )));
        }
        if data.is_empty() {
            self.pending_idr = true;
            return Err(EncoderError::EncodeFailed(
                "VideoToolbox produced empty bitstream".to_string(),
            ));
        }

        let actual_keyframe = cb_keyframe || annex_b_contains_idr(&data, self.config.codec);
        if actual_keyframe {
            self.pending_idr = false;
        } else if is_idr {
            self.pending_idr = true;
        }
        Ok(EncodedPacket {
            data,
            is_keyframe: actual_keyframe,
            codec: self.config.codec,
            backend: EncoderBackendKind::VideoToolbox,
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
