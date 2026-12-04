#![allow(unsafe_code)]

use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VideoCodec, VideoEncoder,
};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void};
use std::ptr;

type CfTypeRef = *const c_void;
type CfStringRef = *const c_void;
type CfDictionaryRef = *const c_void;
type CfMutableDictionaryRef = *mut c_void;
type CfNumberRef = *const c_void;
type CfAllocatorRef = *const c_void;
type VtCompressionSessionRef = *mut c_void;
type CvPixelBufferRef = *mut c_void;
type CmSampleBufferRef = *mut c_void;
type CmBlockBufferRef = *mut c_void;
type CmFormatDescriptionRef = *const c_void;
type OsStatus = i32;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: isize = 3;
const K_CV_PIXEL_FORMAT_420F: u32 = 0x3432_3066;
const K_CM_VIDEO_CODEC_H264: u32 = 0x6176_6331;
const K_CM_VIDEO_CODEC_HEVC: u32 = 0x6876_6331;

#[repr(C)]
#[derive(Clone, Copy)]
struct CmTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

type FnCfRelease = unsafe extern "C" fn(cf: CfTypeRef);
type FnCfStringCreateWithBytes = unsafe extern "C" fn(
    alloc: CfAllocatorRef,
    bytes: *const u8,
    num_bytes: isize,
    encoding: u32,
    is_external: u8,
) -> CfStringRef;
type FnCfNumberCreate = unsafe extern "C" fn(
    alloc: CfAllocatorRef,
    the_type: isize,
    value_ptr: *const c_void,
) -> CfNumberRef;
type FnCfDictionaryCreateMutable = unsafe extern "C" fn(
    alloc: CfAllocatorRef,
    capacity: isize,
    key_cb: *const c_void,
    val_cb: *const c_void,
) -> CfMutableDictionaryRef;
type FnCfDictionarySetValue =
    unsafe extern "C" fn(dict: CfMutableDictionaryRef, key: CfTypeRef, value: CfTypeRef);
type FnVtCompressionSessionCreate = unsafe extern "C" fn(
    allocator: CfAllocatorRef,
    width: i32,
    height: i32,
    codec_type: u32,
    encoder_spec: CfDictionaryRef,
    source_image_attrs: CfDictionaryRef,
    compressed_data_alloc: CfAllocatorRef,
    output_cb: Option<
        unsafe extern "C" fn(
            output_ref_con: *mut c_void,
            source_frame_ref_con: *mut c_void,
            status: OsStatus,
            info_flags: u32,
            sample_buffer: CmSampleBufferRef,
        ),
    >,
    output_ref_con: *mut c_void,
    session_out: *mut VtCompressionSessionRef,
) -> OsStatus;
type FnVtCompressionSessionPrepareToEncodeFrames =
    unsafe extern "C" fn(session: VtCompressionSessionRef) -> OsStatus;
type FnVtCompressionSessionEncodeFrame = unsafe extern "C" fn(
    session: VtCompressionSessionRef,
    image_buffer: CvPixelBufferRef,
    pts: CmTime,
    duration: CmTime,
    frame_props: CfDictionaryRef,
    source_frame_ref_con: *mut c_void,
    info_flags_out: *mut u32,
) -> OsStatus;
type FnVtCompressionSessionCompleteFrames =
    unsafe extern "C" fn(session: VtCompressionSessionRef, until_pts: CmTime) -> OsStatus;
type FnVtCompressionSessionInvalidate = unsafe extern "C" fn(session: VtCompressionSessionRef);
type FnVtSessionSetProperty = unsafe extern "C" fn(
    session: VtCompressionSessionRef,
    key: CfStringRef,
    val: CfTypeRef,
) -> OsStatus;
type FnCvPixelBufferCreate = unsafe extern "C" fn(
    allocator: CfAllocatorRef,
    width: usize,
    height: usize,
    pixel_format: u32,
    attrs: CfDictionaryRef,
    pixel_buffer_out: *mut CvPixelBufferRef,
) -> OsStatus;
type FnCvPixelBufferLockBaseAddress =
    unsafe extern "C" fn(buf: CvPixelBufferRef, flags: u64) -> OsStatus;
type FnCvPixelBufferUnlockBaseAddress =
    unsafe extern "C" fn(buf: CvPixelBufferRef, flags: u64) -> OsStatus;
type FnCvPixelBufferGetBaseAddressOfPlane =
    unsafe extern "C" fn(buf: CvPixelBufferRef, plane: usize) -> *mut c_void;
type FnCvPixelBufferGetBytesPerRowOfPlane =
    unsafe extern "C" fn(buf: CvPixelBufferRef, plane: usize) -> usize;
type FnCmSampleBufferGetFormatDescription =
    unsafe extern "C" fn(sbuf: CmSampleBufferRef) -> CmFormatDescriptionRef;
type FnCmSampleBufferGetDataBuffer =
    unsafe extern "C" fn(sbuf: CmSampleBufferRef) -> CmBlockBufferRef;
type FnCmBlockBufferGetDataPointer = unsafe extern "C" fn(
    bbuf: CmBlockBufferRef,
    offset: usize,
    length_at_offset: *mut usize,
    total_length: *mut usize,
    data_ptr_out: *mut *mut c_char,
) -> OsStatus;
type FnCmBlockBufferCopyDataBytes = unsafe extern "C" fn(
    bbuf: CmBlockBufferRef,
    offset: usize,
    data_length: usize,
    destination: *mut c_void,
) -> OsStatus;
type FnCmVideoFormatDescriptionGetH264ParameterSetAtIndex = unsafe extern "C" fn(
    desc: CmFormatDescriptionRef,
    idx: usize,
    ptr_out: *mut *const u8,
    size_out: *mut usize,
    count_out: *mut usize,
    nal_len_out: *mut c_int,
) -> OsStatus;
type FnCmVideoFormatDescriptionGetHevcParameterSetAtIndex = unsafe extern "C" fn(
    desc: CmFormatDescriptionRef,
    idx: usize,
    ptr_out: *mut *const u8,
    size_out: *mut usize,
    count_out: *mut usize,
    nal_len_out: *mut c_int,
) -> OsStatus;

struct VtFns {
    _cf: Library,
    _vt: Library,
    _cv: Library,
    _cm: Library,
    cf_release: FnCfRelease,
    cf_string_create: FnCfStringCreateWithBytes,
    cf_number_create: FnCfNumberCreate,
    cf_dict_create_mutable: FnCfDictionaryCreateMutable,
    cf_dict_set_value: FnCfDictionarySetValue,
    cf_dict_key_cbs: *const c_void,
    cf_dict_val_cbs: *const c_void,
    cf_bool_true: CfTypeRef,
    cf_bool_false: CfTypeRef,
    vt_create: FnVtCompressionSessionCreate,
    vt_prepare: FnVtCompressionSessionPrepareToEncodeFrames,
    vt_encode_frame: FnVtCompressionSessionEncodeFrame,
    vt_complete_frames: FnVtCompressionSessionCompleteFrames,
    vt_invalidate: FnVtCompressionSessionInvalidate,
    vt_set_property: FnVtSessionSetProperty,
    cv_pb_create: FnCvPixelBufferCreate,
    cv_pb_lock: FnCvPixelBufferLockBaseAddress,
    cv_pb_unlock: FnCvPixelBufferUnlockBaseAddress,
    cv_pb_plane_ptr: FnCvPixelBufferGetBaseAddressOfPlane,
    cv_pb_plane_stride: FnCvPixelBufferGetBytesPerRowOfPlane,
    cm_get_fmt: FnCmSampleBufferGetFormatDescription,
    cm_get_data: FnCmSampleBufferGetDataBuffer,
    cm_block_ptr: FnCmBlockBufferGetDataPointer,
    cm_block_copy: FnCmBlockBufferCopyDataBytes,
    cm_h264_ps: FnCmVideoFormatDescriptionGetH264ParameterSetAtIndex,
    cm_hevc_ps: FnCmVideoFormatDescriptionGetHevcParameterSetAtIndex,
}

impl VtFns {
    fn load() -> Result<Self, EncoderError> {
        let cf = unsafe {
            Library::new("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        }
        .map_err(|e| EncoderError::LibraryNotFound(format!("CoreFoundation: {e}")))?;
        let vt = unsafe {
            Library::new("/System/Library/Frameworks/VideoToolbox.framework/VideoToolbox")
        }
        .map_err(|e| EncoderError::LibraryNotFound(format!("VideoToolbox: {e}")))?;
        let cv =
            unsafe { Library::new("/System/Library/Frameworks/CoreVideo.framework/CoreVideo") }
                .map_err(|e| EncoderError::LibraryNotFound(format!("CoreVideo: {e}")))?;
        let cm =
            unsafe { Library::new("/System/Library/Frameworks/CoreMedia.framework/CoreMedia") }
                .map_err(|e| EncoderError::LibraryNotFound(format!("CoreMedia: {e}")))?;

        macro_rules! sym {
            ($lib:expr, $ty:ty, $name:literal) => {
                *$lib
                    .get::<$ty>($name)
                    .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?
            };
        }
        unsafe {
            let cf_release = sym!(cf, FnCfRelease, b"CFRelease\0");
            let cf_string_create =
                sym!(cf, FnCfStringCreateWithBytes, b"CFStringCreateWithBytes\0");
            let cf_number_create = sym!(cf, FnCfNumberCreate, b"CFNumberCreate\0");
            let cf_dict_create_mutable = sym!(
                cf,
                FnCfDictionaryCreateMutable,
                b"CFDictionaryCreateMutable\0"
            );
            let cf_dict_set_value = sym!(cf, FnCfDictionarySetValue, b"CFDictionarySetValue\0");
            let cf_dict_key_cbs = (&*cf
                .get::<u8>(b"kCFTypeDictionaryKeyCallBacks\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?)
                as *const u8 as *const c_void;
            let cf_dict_val_cbs = (&*cf
                .get::<u8>(b"kCFTypeDictionaryValueCallBacks\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?)
                as *const u8 as *const c_void;
            let cf_bool_true = *sym!(cf, *const CfTypeRef, b"kCFBooleanTrue\0");
            let cf_bool_false = *sym!(cf, *const CfTypeRef, b"kCFBooleanFalse\0");
            let vt_create = sym!(
                vt,
                FnVtCompressionSessionCreate,
                b"VTCompressionSessionCreate\0"
            );
            let vt_prepare = sym!(
                vt,
                FnVtCompressionSessionPrepareToEncodeFrames,
                b"VTCompressionSessionPrepareToEncodeFrames\0"
            );
            let vt_encode_frame = sym!(
                vt,
                FnVtCompressionSessionEncodeFrame,
                b"VTCompressionSessionEncodeFrame\0"
            );
            let vt_complete_frames = sym!(
                vt,
                FnVtCompressionSessionCompleteFrames,
                b"VTCompressionSessionCompleteFrames\0"
            );
            let vt_invalidate = sym!(
                vt,
                FnVtCompressionSessionInvalidate,
                b"VTCompressionSessionInvalidate\0"
            );
            let vt_set_property = sym!(vt, FnVtSessionSetProperty, b"VTSessionSetProperty\0");
            let cv_pb_create = sym!(cv, FnCvPixelBufferCreate, b"CVPixelBufferCreate\0");
            let cv_pb_lock = sym!(
                cv,
                FnCvPixelBufferLockBaseAddress,
                b"CVPixelBufferLockBaseAddress\0"
            );
            let cv_pb_unlock = sym!(
                cv,
                FnCvPixelBufferUnlockBaseAddress,
                b"CVPixelBufferUnlockBaseAddress\0"
            );
            let cv_pb_plane_ptr = sym!(
                cv,
                FnCvPixelBufferGetBaseAddressOfPlane,
                b"CVPixelBufferGetBaseAddressOfPlane\0"
            );
            let cv_pb_plane_stride = sym!(
                cv,
                FnCvPixelBufferGetBytesPerRowOfPlane,
                b"CVPixelBufferGetBytesPerRowOfPlane\0"
            );
            let cm_get_fmt = sym!(
                cm,
                FnCmSampleBufferGetFormatDescription,
                b"CMSampleBufferGetFormatDescription\0"
            );
            let cm_get_data = sym!(
                cm,
                FnCmSampleBufferGetDataBuffer,
                b"CMSampleBufferGetDataBuffer\0"
            );
            let cm_block_ptr = sym!(
                cm,
                FnCmBlockBufferGetDataPointer,
                b"CMBlockBufferGetDataPointer\0"
            );
            let cm_block_copy = sym!(
                cm,
                FnCmBlockBufferCopyDataBytes,
                b"CMBlockBufferCopyDataBytes\0"
            );
            let cm_h264_ps = sym!(
                cm,
                FnCmVideoFormatDescriptionGetH264ParameterSetAtIndex,
                b"CMVideoFormatDescriptionGetH264ParameterSetAtIndex\0"
            );
            let cm_hevc_ps = sym!(
                cm,
                FnCmVideoFormatDescriptionGetHevcParameterSetAtIndex,
                b"CMVideoFormatDescriptionGetHEVCParameterSetAtIndex\0"
            );

            Ok(Self {
                _cf: cf,
                _vt: vt,
                _cv: cv,
                _cm: cm,
                cf_release,
                cf_string_create,
                cf_number_create,
                cf_dict_create_mutable,
                cf_dict_set_value,
                cf_dict_key_cbs,
                cf_dict_val_cbs,
                cf_bool_true,
                cf_bool_false,
                vt_create,
                vt_prepare,
                vt_encode_frame,
                vt_complete_frames,
                vt_invalidate,
                vt_set_property,
                cv_pb_create,
                cv_pb_lock,
                cv_pb_unlock,
                cv_pb_plane_ptr,
                cv_pb_plane_stride,
                cm_get_fmt,
                cm_get_data,
                cm_block_ptr,
                cm_block_copy,
                cm_h264_ps,
                cm_hevc_ps,
            })
        }
    }

    unsafe fn cf_str(&self, s: &str) -> CfStringRef {
        (self.cf_string_create)(
            ptr::null(),
            s.as_ptr(),
            s.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
            0,
        )
    }

    unsafe fn set_prop_bool(&self, sess: VtCompressionSessionRef, key: &str, val: bool) {
        let k = self.cf_str(key);
        let v = if val {
            self.cf_bool_true
        } else {
            self.cf_bool_false
        };
        let _ = (self.vt_set_property)(sess, k, v);
        (self.cf_release)(k);
    }

    unsafe fn set_prop_i32(&self, sess: VtCompressionSessionRef, key: &str, val: i32) {
        let k = self.cf_str(key);
        let n = (self.cf_number_create)(
            ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&val as *const i32) as *const c_void,
        );
        let _ = (self.vt_set_property)(sess, k, n);
        (self.cf_release)(n);
        (self.cf_release)(k);
    }

    unsafe fn set_prop_str(&self, sess: VtCompressionSessionRef, key: &str, val: &str) {
        let k = self.cf_str(key);
        let v = self.cf_str(val);
        let _ = (self.vt_set_property)(sess, k, v);
        (self.cf_release)(v);
        (self.cf_release)(k);
    }
}

struct CallbackSink {
    fns: *const VtFns,
    codec: VideoCodec,
    output: Vec<u8>,
    is_keyframe: bool,
    error: Option<OsStatus>,
}

unsafe extern "C" fn vt_output_callback(
    output_ref_con: *mut c_void,
    _source_frame_ref_con: *mut c_void,
    status: OsStatus,
    _info_flags: u32,
    sample_buffer: CmSampleBufferRef,
) {
    let sink = &mut *(output_ref_con as *mut CallbackSink);
    if status != 0 || sample_buffer.is_null() {
        sink.error = Some(status);
        return;
    }
    let fns = &*sink.fns;
    sink.output.clear();
    let fmt = (fns.cm_get_fmt)(sample_buffer);
    if !fmt.is_null() {
        let mut count = 0usize;
        let mut nal_len = 4 as c_int;
        let query_ok = match sink.codec {
            VideoCodec::H264 => {
                (fns.cm_h264_ps)(
                    fmt,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut count,
                    &mut nal_len,
                ) == 0
            }
            VideoCodec::Hevc => {
                (fns.cm_hevc_ps)(
                    fmt,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut count,
                    &mut nal_len,
                ) == 0
            }
            VideoCodec::LosslessZstd => false,
        };
        if query_ok && count > 0 {
            for idx in 0..count {
                let mut ps_ptr: *const u8 = ptr::null();
                let mut ps_len = 0usize;
                let st = match sink.codec {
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
                };
                if st == 0 && !ps_ptr.is_null() && ps_len > 0 {
                    sink.output.extend_from_slice(&[0, 0, 0, 1]);
                    sink.output
                        .extend_from_slice(std::slice::from_raw_parts(ps_ptr, ps_len));
                }
            }
        }
    }

    let data_buf = (fns.cm_get_data)(sample_buffer);
    if data_buf.is_null() {
        return;
    }
    let mut at_off = 0usize;
    let mut total = 0usize;
    let mut raw: *mut c_char = ptr::null_mut();
    if (fns.cm_block_ptr)(data_buf, 0, &mut at_off, &mut total, &mut raw) != 0 || total == 0 {
        return;
    }
    let copied: Vec<u8>;
    let bytes: &[u8] = if at_off >= total && !raw.is_null() {
        std::slice::from_raw_parts(raw as *const u8, total)
    } else {
        let mut buf = vec![0u8; total];
        if (fns.cm_block_copy)(data_buf, 0, total, buf.as_mut_ptr() as *mut c_void) != 0 {
            return;
        }
        copied = buf;
        &copied
    };
    let mut pos = 0usize;
    let mut key = false;
    while pos + 4 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        pos += 4;
        if pos + len > bytes.len() || len == 0 {
            break;
        }
        let nal = &bytes[pos..pos + len];
        let is_idr = match sink.codec {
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
        sink.output.extend_from_slice(&[0, 0, 0, 1]);
        sink.output.extend_from_slice(nal);
        pos += len;
    }
    sink.is_keyframe = key;
}

pub fn probe_videotoolbox_available() -> bool {
    VtFns::load().is_ok()
}

pub struct VideoToolboxEncoder {
    fns: Box<VtFns>,
    sink: Box<CallbackSink>,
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
        let fns = Box::new(VtFns::load()?);
        let fns_ptr: *const VtFns = &*fns;
        let mut sink = Box::new(CallbackSink {
            fns: fns_ptr,
            codec: config.codec,
            output: Vec::new(),
            is_keyframe: false,
            error: None,
        });
        let sink_ptr: *mut c_void = (&mut *sink as *mut CallbackSink) as *mut c_void;

        let mut session: VtCompressionSessionRef = ptr::null_mut();
        unsafe {
            let spec = (fns.cf_dict_create_mutable)(
                ptr::null(),
                2,
                fns.cf_dict_key_cbs,
                fns.cf_dict_val_cbs,
            );
            let k_enable = fns.cf_str("EnableHardwareAcceleratedVideoEncoder");
            (fns.cf_dict_set_value)(spec, k_enable, fns.cf_bool_true);
            let st = (fns.vt_create)(
                ptr::null(),
                config.width as i32,
                config.height as i32,
                codec_type,
                spec,
                ptr::null(),
                ptr::null(),
                Some(vt_output_callback),
                sink_ptr,
                &mut session,
            );
            (fns.cf_release)(k_enable);
            (fns.cf_release)(spec);
            if st != 0 || session.is_null() {
                return Err(EncoderError::UnsupportedDevice(format!(
                    "VTCompressionSessionCreate failed ({st})"
                )));
            }
            fns.set_prop_bool(session, "RealTime", true);
            fns.set_prop_bool(session, "AllowFrameReordering", false);
            fns.set_prop_i32(session, "AverageBitRate", config.bitrate_bps as i32);
            fns.set_prop_i32(session, "ExpectedFrameRate", config.fps as i32);
            fns.set_prop_i32(
                session,
                "MaxKeyFrameInterval",
                (config.fps.saturating_mul(10).max(60)) as i32,
            );
            fns.set_prop_str(session, "ColorPrimaries", "ITU_R_709_2");
            fns.set_prop_str(session, "TransferFunction", "ITU_R_709_2");
            fns.set_prop_str(session, "YCbCrMatrix", "ITU_R_709_2");
            let prep = (fns.vt_prepare)(session);
            if prep != 0 {
                (fns.vt_invalidate)(session);
                (fns.cf_release)(session);
                return Err(EncoderError::EncodeFailed(format!(
                    "VTCompressionSessionPrepareToEncodeFrames failed ({prep})"
                )));
            }
        }

        Ok(Self {
            fns,
            sink,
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
                (self.fns.vt_invalidate)(self.session);
                (self.fns.cf_release)(self.session);
            }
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

        unsafe {
            (self.fns.cv_pb_lock)(pb, 0);
            let y_dst = (self.fns.cv_pb_plane_ptr)(pb, 0) as *mut u8;
            let y_stride = (self.fns.cv_pb_plane_stride)(pb, 0);
            for row in 0..h {
                ptr::copy_nonoverlapping(nv12.as_ptr().add(row * w), y_dst.add(row * y_stride), w);
            }
            let uv_dst = (self.fns.cv_pb_plane_ptr)(pb, 1) as *mut u8;
            let uv_stride = (self.fns.cv_pb_plane_stride)(pb, 1);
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
        self.sink.output.clear();
        self.sink.error = None;
        self.sink.is_keyframe = false;

        let enc_st = unsafe {
            let mut frame_props: CfMutableDictionaryRef = ptr::null_mut();
            let mut key_force: CfStringRef = ptr::null();
            if is_idr {
                frame_props = (self.fns.cf_dict_create_mutable)(
                    ptr::null(),
                    1,
                    self.fns.cf_dict_key_cbs,
                    self.fns.cf_dict_val_cbs,
                );
                key_force = self.fns.cf_str("ForceKeyFrame");
                (self.fns.cf_dict_set_value)(frame_props, key_force, self.fns.cf_bool_true);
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
                (self.fns.cf_release)(key_force);
                (self.fns.cf_release)(frame_props);
            }
            let st2 = if st1 == 0 {
                (self.fns.vt_complete_frames)(self.session, pts)
            } else {
                st1
            };
            (self.fns.cf_release)(pb);
            st2
        };

        if enc_st != 0 {
            return Err(EncoderError::EncodeFailed(format!(
                "VTCompressionSessionEncodeFrame failed ({enc_st})"
            )));
        }
        if let Some(cb_err) = self.sink.error {
            return Err(EncoderError::EncodeFailed(format!(
                "VideoToolbox output callback failed ({cb_err})"
            )));
        }

        if is_idr {
            self.pending_idr = false;
        }
        self.frame_index += 1;
        Ok(EncodedPacket {
            data: std::mem::take(&mut self.sink.output),
            is_keyframe: self.sink.is_keyframe || is_idr,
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
