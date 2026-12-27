#![allow(unsafe_code)]

use crate::EncoderError;
use libloading::Library;
use std::ffi::{c_char, c_int, c_void};
use std::ptr;

pub(crate) type CfTypeRef = *const c_void;
pub(crate) type CfStringRef = *const c_void;
pub(crate) type CfDictionaryRef = *const c_void;
pub(crate) type CfMutableDictionaryRef = *mut c_void;
pub(crate) type CfNumberRef = *const c_void;
pub(crate) type CfAllocatorRef = *const c_void;
pub(crate) type VtCompressionSessionRef = *mut c_void;
pub(crate) type CvPixelBufferRef = *mut c_void;
pub(crate) type CmSampleBufferRef = *mut c_void;
pub(crate) type CmBlockBufferRef = *mut c_void;
pub(crate) type CmFormatDescriptionRef = *const c_void;
pub(crate) type OsStatus = i32;

pub(crate) const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
pub(crate) const K_CF_NUMBER_SINT32_TYPE: isize = 3;
pub(crate) const K_CV_PIXEL_FORMAT_420F: u32 = 0x3432_3066;
pub(crate) const K_CM_VIDEO_CODEC_H264: u32 = 0x6176_6331;
pub(crate) const K_CM_VIDEO_CODEC_HEVC: u32 = 0x6876_6331;

#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct CmTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}

pub(crate) const K_CM_TIME_INVALID: CmTime = CmTime {
    value: 0,
    timescale: 0,
    flags: 0,
    epoch: 0,
};

pub(crate) type FnCfRelease = unsafe extern "C" fn(cf: CfTypeRef);
pub(crate) type FnCfStringCreateWithBytes = unsafe extern "C" fn(
    alloc: CfAllocatorRef,
    bytes: *const u8,
    num_bytes: isize,
    encoding: u32,
    is_external: u8,
) -> CfStringRef;
pub(crate) type FnCfNumberCreate = unsafe extern "C" fn(
    alloc: CfAllocatorRef,
    the_type: isize,
    value_ptr: *const c_void,
) -> CfNumberRef;
pub(crate) type FnCfDictionaryCreateMutable = unsafe extern "C" fn(
    alloc: CfAllocatorRef,
    capacity: isize,
    key_cb: *const c_void,
    val_cb: *const c_void,
) -> CfMutableDictionaryRef;
pub(crate) type FnCfDictionarySetValue =
    unsafe extern "C" fn(dict: CfMutableDictionaryRef, key: CfTypeRef, value: CfTypeRef);
pub(crate) type FnVtCompressionSessionCreate = unsafe extern "C" fn(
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
pub(crate) type FnVtCompressionSessionPrepareToEncodeFrames =
    unsafe extern "C" fn(session: VtCompressionSessionRef) -> OsStatus;
pub(crate) type FnVtCompressionSessionEncodeFrame = unsafe extern "C" fn(
    session: VtCompressionSessionRef,
    image_buffer: CvPixelBufferRef,
    pts: CmTime,
    duration: CmTime,
    frame_props: CfDictionaryRef,
    source_frame_ref_con: *mut c_void,
    info_flags_out: *mut u32,
) -> OsStatus;
pub(crate) type FnVtCompressionSessionCompleteFrames =
    unsafe extern "C" fn(session: VtCompressionSessionRef, until_pts: CmTime) -> OsStatus;
pub(crate) type FnVtCompressionSessionInvalidate =
    unsafe extern "C" fn(session: VtCompressionSessionRef);
pub(crate) type FnVtSessionSetProperty = unsafe extern "C" fn(
    session: VtCompressionSessionRef,
    key: CfStringRef,
    val: CfTypeRef,
) -> OsStatus;
pub(crate) type FnCvPixelBufferCreate = unsafe extern "C" fn(
    allocator: CfAllocatorRef,
    width: usize,
    height: usize,
    pixel_format: u32,
    attrs: CfDictionaryRef,
    pixel_buffer_out: *mut CvPixelBufferRef,
) -> OsStatus;
pub(crate) type FnCvPixelBufferLockBaseAddress =
    unsafe extern "C" fn(buf: CvPixelBufferRef, flags: u64) -> OsStatus;
pub(crate) type FnCvPixelBufferUnlockBaseAddress =
    unsafe extern "C" fn(buf: CvPixelBufferRef, flags: u64) -> OsStatus;
pub(crate) type FnCvPixelBufferGetBaseAddressOfPlane =
    unsafe extern "C" fn(buf: CvPixelBufferRef, plane: usize) -> *mut c_void;
pub(crate) type FnCvPixelBufferGetBytesPerRowOfPlane =
    unsafe extern "C" fn(buf: CvPixelBufferRef, plane: usize) -> usize;
pub(crate) type FnCmSampleBufferGetFormatDescription =
    unsafe extern "C" fn(sbuf: CmSampleBufferRef) -> CmFormatDescriptionRef;
pub(crate) type FnCmSampleBufferGetDataBuffer =
    unsafe extern "C" fn(sbuf: CmSampleBufferRef) -> CmBlockBufferRef;
pub(crate) type FnCmBlockBufferGetDataPointer = unsafe extern "C" fn(
    bbuf: CmBlockBufferRef,
    offset: usize,
    length_at_offset: *mut usize,
    total_length: *mut usize,
    data_ptr_out: *mut *mut c_char,
) -> OsStatus;
pub(crate) type FnCmBlockBufferCopyDataBytes = unsafe extern "C" fn(
    bbuf: CmBlockBufferRef,
    offset: usize,
    data_length: usize,
    destination: *mut c_void,
) -> OsStatus;
pub(crate) type FnCmVideoFormatDescriptionGetH264ParameterSetAtIndex =
    unsafe extern "C" fn(
        desc: CmFormatDescriptionRef,
        idx: usize,
        ptr_out: *mut *const u8,
        size_out: *mut usize,
        count_out: *mut usize,
        nal_len_out: *mut c_int,
    ) -> OsStatus;
pub(crate) type FnCmVideoFormatDescriptionGetHevcParameterSetAtIndex =
    unsafe extern "C" fn(
        desc: CmFormatDescriptionRef,
        idx: usize,
        ptr_out: *mut *const u8,
        size_out: *mut usize,
        count_out: *mut usize,
        nal_len_out: *mut c_int,
    ) -> OsStatus;

pub(crate) struct VtFns {
    _cf: Library,
    _vt: Library,
    _cv: Library,
    _cm: Library,
    pub cf_release: FnCfRelease,
    pub cf_string_create: FnCfStringCreateWithBytes,
    pub cf_number_create: FnCfNumberCreate,
    pub cf_dict_create_mutable: FnCfDictionaryCreateMutable,
    pub cf_dict_set_value: FnCfDictionarySetValue,
    pub cf_dict_key_cbs: *const c_void,
    pub cf_dict_val_cbs: *const c_void,
    pub cf_bool_true: CfTypeRef,
    pub cf_bool_false: CfTypeRef,
    pub vt_create: FnVtCompressionSessionCreate,
    pub vt_prepare: FnVtCompressionSessionPrepareToEncodeFrames,
    pub vt_encode_frame: FnVtCompressionSessionEncodeFrame,
    pub vt_complete_frames: FnVtCompressionSessionCompleteFrames,
    pub vt_invalidate: FnVtCompressionSessionInvalidate,
    pub vt_set_property: FnVtSessionSetProperty,
    pub vt_force_key_frame_key: CfStringRef,
    pub vt_allow_open_gop_key: Option<CfStringRef>,
    pub cv_pb_create: FnCvPixelBufferCreate,
    pub cv_pb_lock: FnCvPixelBufferLockBaseAddress,
    pub cv_pb_unlock: FnCvPixelBufferUnlockBaseAddress,
    pub cv_pb_plane_ptr: FnCvPixelBufferGetBaseAddressOfPlane,
    pub cv_pb_plane_stride: FnCvPixelBufferGetBytesPerRowOfPlane,
    pub cm_get_fmt: FnCmSampleBufferGetFormatDescription,
    pub cm_get_data: FnCmSampleBufferGetDataBuffer,
    pub cm_block_ptr: FnCmBlockBufferGetDataPointer,
    pub cm_block_copy: FnCmBlockBufferCopyDataBytes,
    pub cm_h264_ps: FnCmVideoFormatDescriptionGetH264ParameterSetAtIndex,
    pub cm_hevc_ps: FnCmVideoFormatDescriptionGetHevcParameterSetAtIndex,
}

unsafe impl Send for VtFns {}
unsafe impl Sync for VtFns {}

impl VtFns {
    pub(crate) fn load() -> Result<Self, EncoderError> {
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
            let cf_dict_key_cbs = sym!(cf, *const c_void, b"kCFTypeDictionaryKeyCallBacks\0");
            let cf_dict_val_cbs = sym!(cf, *const c_void, b"kCFTypeDictionaryValueCallBacks\0");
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
            let vt_force_key_frame_key = *sym!(
                vt,
                *const CfStringRef,
                b"kVTEncodeFrameOptionKey_ForceKeyFrame\0"
            );
            let vt_allow_open_gop_key = vt
                .get::<*const CfStringRef>(b"kVTCompressionPropertyKey_AllowOpenGOP\0")
                .ok()
                .map(|s| **s);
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
                vt_force_key_frame_key,
                vt_allow_open_gop_key,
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

    pub(crate) unsafe fn cf_str(&self, s: &str) -> CfStringRef {
        unsafe {
            (self.cf_string_create)(
                ptr::null(),
                s.as_ptr(),
                s.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        }
    }

    pub(crate) unsafe fn set_prop_bool_ref(
        &self,
        sess: VtCompressionSessionRef,
        key: CfStringRef,
        val: bool,
    ) {
        if key.is_null() {
            return;
        }
        unsafe {
            let v = if val {
                self.cf_bool_true
            } else {
                self.cf_bool_false
            };
            let _ = (self.vt_set_property)(sess, key, v);
        }
    }

    pub(crate) unsafe fn set_prop_bool(&self, sess: VtCompressionSessionRef, key: &str, val: bool) {
        unsafe {
            let k = self.cf_str(key);
            if k.is_null() {
                return;
            }
            let v = if val {
                self.cf_bool_true
            } else {
                self.cf_bool_false
            };
            let _ = (self.vt_set_property)(sess, k, v);
            (self.cf_release)(k);
        }
    }

    pub(crate) unsafe fn set_prop_i32(&self, sess: VtCompressionSessionRef, key: &str, val: i32) {
        unsafe {
            let k = self.cf_str(key);
            let n = (self.cf_number_create)(
                ptr::null(),
                K_CF_NUMBER_SINT32_TYPE,
                (&val as *const i32) as *const c_void,
            );
            if !k.is_null() && !n.is_null() {
                let _ = (self.vt_set_property)(sess, k, n);
            }
            if !n.is_null() {
                (self.cf_release)(n);
            }
            if !k.is_null() {
                (self.cf_release)(k);
            }
        }
    }

    pub(crate) unsafe fn set_prop_str(&self, sess: VtCompressionSessionRef, key: &str, val: &str) {
        unsafe {
            let k = self.cf_str(key);
            let v = self.cf_str(val);
            if !k.is_null() && !v.is_null() {
                let _ = (self.vt_set_property)(sess, k, v);
            }
            if !v.is_null() {
                (self.cf_release)(v);
            }
            if !k.is_null() {
                (self.cf_release)(k);
            }
        }
    }
}
