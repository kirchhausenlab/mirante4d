#![allow(unsafe_code)]

use crate::{EncoderError, VideoCodec};
use libloading::Library;
use std::ffi::c_void;
use std::ptr;

pub(crate) type HResult = i32;

#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Guid {
    pub d1: u32,
    pub d2: u16,
    pub d3: u16,
    pub d4: [u8; 8],
}

#[allow(dead_code)]
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct MftRegisterTypeInfo {
    pub guid_major_type: Guid,
    pub guid_subtype: Guid,
}

#[allow(dead_code)]
#[repr(C)]
pub(crate) struct MftOutputStreamInfo {
    pub flags: u32,
    pub size: u32,
    pub alignment: u32,
}

#[allow(dead_code)]
#[repr(C)]
pub(crate) struct MftOutputDataBuffer {
    pub stream_id: u32,
    pub sample: *mut c_void,
    pub status: u32,
    pub events: *mut c_void,
}

#[allow(dead_code)]
#[repr(C)]
pub(crate) struct VariantBool {
    pub vt: u16,
    pub r1: u16,
    pub r2: u16,
    pub r3: u16,
    pub val: i16,
    pub pad1: [u16; 3],
    pub pad2: u64,
}

#[allow(dead_code)]
#[repr(C)]
pub(crate) struct VariantU32 {
    pub vt: u16,
    pub r1: u16,
    pub r2: u16,
    pub r3: u16,
    pub val: u32,
    pub pad1: u32,
    pub pad2: u64,
}

pub(crate) const MF_VERSION: u32 = 0x0002_0070;
pub(crate) const MFT_ENUM_FLAG_SYNCMFT: u32 = 0x0000_0001;
pub(crate) const MFT_ENUM_FLAG_SORTANDFILTER: u32 = 0x0000_0040;
pub(crate) const COINIT_MULTITHREADED: u32 = 0x0;
pub(crate) const S_OK: HResult = 0;
pub(crate) const S_FALSE: HResult = 1;
pub(crate) const RPC_E_CHANGED_MODE: HResult = 0x8001_0106u32 as i32;
pub(crate) const MFT_MESSAGE_NOTIFY_BEGIN_STREAMING: u32 = 0x1000_0000;
pub(crate) const MFT_MESSAGE_NOTIFY_START_OF_STREAM: u32 = 0x1000_0003;
pub(crate) const MFT_MESSAGE_NOTIFY_END_STREAMING: u32 = 0x1000_0001;
pub(crate) const MF_E_TRANSFORM_NEED_MORE_INPUT: HResult = 0xC00D_6D72u32 as i32;
pub(crate) const MF_E_TRANSFORM_STREAM_CHANGE: HResult = 0xC00D_6D61u32 as i32;
pub(crate) const MF_E_NOTACCEPTING: HResult = 0xC00D_36B5u32 as i32;
pub(crate) const MFT_OUTPUT_STREAM_PROVIDES_SAMPLES: u32 = 0x0000_0100;
pub(crate) const E_AV_ENC_COMMON_RATE_CONTROL_MODE_CBR: u32 = 0;
pub(crate) const E_AV_ENC_H264_VPROFILE_BASE: u32 = 66;

pub(crate) const MFT_CATEGORY_VIDEO_ENCODER: Guid = Guid {
    d1: 0xf79e_ac7d,
    d2: 0xe545,
    d3: 0x4387,
    d4: [0xbd, 0xee, 0xd6, 0x47, 0xd7, 0xbd, 0xe4, 0x2a],
};
pub(crate) const IID_IMF_TRANSFORM: Guid = Guid {
    d1: 0xbf94_c121,
    d2: 0x5b05,
    d3: 0x4e6f,
    d4: [0x80, 0x00, 0xba, 0x59, 0x89, 0x61, 0x41, 0x4d],
};
pub(crate) const IID_ICODEC_API: Guid = Guid {
    d1: 0x901d_b4c7,
    d2: 0x31ce,
    d3: 0x41a2,
    d4: [0x85, 0xdc, 0x8f, 0xa0, 0xbf, 0x41, 0xb8, 0xda],
};
pub(crate) const CODECAPI_AV_LOW_LATENCY_MODE: Guid = Guid {
    d1: 0x9c27_891a,
    d2: 0xed7a,
    d3: 0x40e1,
    d4: [0x88, 0xe8, 0xb2, 0x27, 0x27, 0xa0, 0x24, 0xee],
};
pub(crate) const CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME: Guid = Guid {
    d1: 0x398c_1b98,
    d2: 0x8353,
    d3: 0x475a,
    d4: [0x9e, 0xf2, 0x8f, 0x26, 0x5d, 0x26, 0x03, 0x45],
};
pub(crate) const CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE: Guid = Guid {
    d1: 0x1c06_08e9,
    d2: 0x370c,
    d3: 0x4710,
    d4: [0x8a, 0x58, 0xcb, 0x61, 0x81, 0xc4, 0x24, 0x23],
};
pub(crate) const CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE: Guid = Guid {
    d1: 0xf722_2374,
    d2: 0x2144,
    d3: 0x4815,
    d4: [0xb5, 0x50, 0xa3, 0x7f, 0x8e, 0x12, 0xee, 0x52],
};
pub(crate) const CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT: Guid = Guid {
    d1: 0x8d39_0aac,
    d2: 0xdc5c,
    d3: 0x4200,
    d4: [0xb5, 0x7f, 0x81, 0x4d, 0x04, 0xba, 0xba, 0xb2],
};
pub(crate) const CODECAPI_AV_ENC_MPV_GOP_SIZE: Guid = Guid {
    d1: 0x95f3_1b26,
    d2: 0x95a4,
    d3: 0x41aa,
    d4: [0x93, 0x03, 0x24, 0x6a, 0x7f, 0xc6, 0xee, 0xf1],
};
pub(crate) const MF_MT_MPEG2_PROFILE: Guid = Guid {
    d1: 0xad76_a80b,
    d2: 0x2d5c,
    d3: 0x4e0b,
    d4: [0xb3, 0x75, 0x64, 0xe5, 0x20, 0x13, 0x70, 0x36],
};
pub(crate) const MF_MT_MAJOR_TYPE: Guid = Guid {
    d1: 0x48eb_a18e,
    d2: 0xf8c9,
    d3: 0x4687,
    d4: [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f],
};
pub(crate) const MF_MT_SUBTYPE: Guid = Guid {
    d1: 0xf7e3_4c9a,
    d2: 0x42e8,
    d3: 0x4714,
    d4: [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5],
};
pub(crate) const MF_MT_AVG_BITRATE: Guid = Guid {
    d1: 0x2033_2624,
    d2: 0xfb0d,
    d3: 0x4d9e,
    d4: [0xbd, 0x0d, 0xcb, 0xf6, 0x78, 0x6c, 0x10, 0x2e],
};
pub(crate) const MF_MT_INTERLACE_MODE: Guid = Guid {
    d1: 0xe272_4bb8,
    d2: 0xe676,
    d3: 0x4806,
    d4: [0xb4, 0xb2, 0xa8, 0xd6, 0xef, 0xb4, 0x4c, 0xcd],
};
pub(crate) const MF_MT_FRAME_SIZE: Guid = Guid {
    d1: 0x1652_c33d,
    d2: 0xd6b2,
    d3: 0x4012,
    d4: [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d],
};
pub(crate) const MF_MT_FRAME_RATE: Guid = Guid {
    d1: 0xc459_a2e8,
    d2: 0x3d2c,
    d3: 0x4e44,
    d4: [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0],
};
pub(crate) const MF_MT_VIDEO_NOMINAL_RANGE: Guid = Guid {
    d1: 0xc21b_8ee5,
    d2: 0xb956,
    d3: 0x4071,
    d4: [0x8d, 0xaf, 0x32, 0x5e, 0xdf, 0x5c, 0xab, 0x11],
};
pub(crate) const MF_MT_VIDEO_PRIMARIES: Guid = Guid {
    d1: 0xdbfb_e4d7,
    d2: 0x0740,
    d3: 0x4ee0,
    d4: [0x81, 0x92, 0x85, 0x0a, 0xb0, 0xe2, 0x19, 0x35],
};
pub(crate) const MF_MT_TRANSFER_FUNCTION: Guid = Guid {
    d1: 0x5fb0_fce9,
    d2: 0xbe5c,
    d3: 0x4935,
    d4: [0xa8, 0x11, 0xec, 0x83, 0x8f, 0x8e, 0xed, 0x93],
};
pub(crate) const MF_MT_YUV_MATRIX: Guid = Guid {
    d1: 0x3e23_d450,
    d2: 0x2c75,
    d3: 0x4d25,
    d4: [0xa0, 0x0e, 0xb9, 0x16, 0x70, 0xd1, 0x23, 0x27],
};
pub(crate) const MF_MEDIA_TYPE_VIDEO: Guid = Guid {
    d1: 0x7364_6976,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
pub(crate) const MF_VIDEO_FORMAT_NV12: Guid = Guid {
    d1: 0x3231_564e,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
pub(crate) const MF_VIDEO_FORMAT_H264: Guid = Guid {
    d1: 0x3436_3248,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
pub(crate) const MF_VIDEO_FORMAT_HEVC: Guid = Guid {
    d1: 0x4356_4548,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};

pub(crate) type FnMfStartup = unsafe extern "system" fn(version: u32, flags: u32) -> HResult;
pub(crate) type FnMfShutdown = unsafe extern "system" fn() -> HResult;
pub(crate) type FnMftEnumEx = unsafe extern "system" fn(
    category: Guid,
    flags: u32,
    input_type: *const MftRegisterTypeInfo,
    output_type: *const MftRegisterTypeInfo,
    activates_out: *mut *mut *mut c_void,
    count_out: *mut u32,
) -> HResult;
pub(crate) type FnMfCreateMediaType = unsafe extern "system" fn(out: *mut *mut c_void) -> HResult;
pub(crate) type FnMfCreateSample = unsafe extern "system" fn(out: *mut *mut c_void) -> HResult;
pub(crate) type FnMfCreateMemoryBuffer =
    unsafe extern "system" fn(max_len: u32, out: *mut *mut c_void) -> HResult;
pub(crate) type FnCoTaskMemFree = unsafe extern "system" fn(pv: *mut c_void);
pub(crate) type FnCoInitializeEx =
    unsafe extern "system" fn(reserved: *mut c_void, coinit: u32) -> HResult;
pub(crate) type FnCoUninitialize = unsafe extern "system" fn();

pub(crate) unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        unsafe {
            let vt = *(obj as *const *const *const c_void);
            let release = std::mem::transmute::<
                *const c_void,
                unsafe extern "system" fn(*mut c_void) -> u32,
            >(*vt.add(2));
            release(obj);
        }
    }
}

pub(crate) struct ComPtr(pub(crate) *mut c_void);

impl ComPtr {
    pub(crate) fn null() -> Self {
        Self(ptr::null_mut())
    }

    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.0
    }

    pub(crate) fn as_mut_ptr(&mut self) -> *mut *mut c_void {
        &mut self.0
    }

    pub(crate) fn is_null(&self) -> bool {
        self.0.is_null()
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { com_release(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

pub(crate) unsafe fn com_query_interface(obj: *mut c_void, iid: &Guid) -> *mut c_void {
    unsafe {
        let vt = *(obj as *const *const *const c_void);
        let qi = std::mem::transmute::<
            *const c_void,
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
        >(*vt);
        let mut out = ptr::null_mut();
        if qi(obj, iid, &mut out) >= 0 {
            out
        } else {
            ptr::null_mut()
        }
    }
}

pub(crate) unsafe fn attr_set_guid(obj: *mut c_void, key: &Guid, val: &Guid) -> HResult {
    unsafe {
        let vt = *(obj as *const *const *const c_void);
        let f = std::mem::transmute::<
            *const c_void,
            unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid) -> HResult,
        >(*vt.add(24));
        f(obj, key, val)
    }
}

pub(crate) unsafe fn attr_set_u32(obj: *mut c_void, key: &Guid, val: u32) -> HResult {
    unsafe {
        let vt = *(obj as *const *const *const c_void);
        let f = std::mem::transmute::<
            *const c_void,
            unsafe extern "system" fn(*mut c_void, *const Guid, u32) -> HResult,
        >(*vt.add(21));
        f(obj, key, val)
    }
}

pub(crate) unsafe fn attr_set_u64(obj: *mut c_void, key: &Guid, val: u64) -> HResult {
    unsafe {
        let vt = *(obj as *const *const *const c_void);
        let f = std::mem::transmute::<
            *const c_void,
            unsafe extern "system" fn(*mut c_void, *const Guid, u64) -> HResult,
        >(*vt.add(22));
        f(obj, key, val)
    }
}

pub(crate) unsafe fn codec_api_set_bool(obj: *mut c_void, key: &Guid, val: bool) -> HResult {
    unsafe {
        let vt = *(obj as *const *const *const c_void);
        let set_val = std::mem::transmute::<*const c_void, FnSetCodecVal>(*vt.add(9));
        let v = VariantBool {
            vt: 11,
            r1: 0,
            r2: 0,
            r3: 0,
            val: if val { -1 } else { 0 },
            pad1: [0; 3],
            pad2: 0,
        };
        set_val(obj, key, (&v as *const VariantBool) as *const c_void)
    }
}

pub(crate) unsafe fn codec_api_set_u32(obj: *mut c_void, key: &Guid, val: u32) -> HResult {
    unsafe {
        let vt = *(obj as *const *const *const c_void);
        let set_val = std::mem::transmute::<*const c_void, FnSetCodecVal>(*vt.add(9));
        let v = VariantU32 {
            vt: 19,
            r1: 0,
            r2: 0,
            r3: 0,
            val,
            pad1: 0,
            pad2: 0,
        };
        set_val(obj, key, (&v as *const VariantU32) as *const c_void)
    }
}

pub(crate) struct ComInitGuard<'a> {
    fns: &'a MfFns,
    should_uninit: bool,
}

impl<'a> ComInitGuard<'a> {
    pub(crate) fn init_mta(fns: &'a MfFns) -> Result<Self, EncoderError> {
        let hr = unsafe { (fns.co_initialize_ex)(ptr::null_mut(), COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                fns,
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                fns,
                should_uninit: false,
            })
        } else {
            Err(EncoderError::UnsupportedDevice(format!(
                "CoInitializeEx failed (0x{:08x})",
                hr as u32
            )))
        }
    }
}

impl Drop for ComInitGuard<'_> {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { (self.fns.co_uninitialize)() };
            self.should_uninit = false;
        }
    }
}

pub(crate) struct MfSessionGuard<'a> {
    fns: &'a MfFns,
}

impl<'a> MfSessionGuard<'a> {
    pub(crate) fn startup(fns: &'a MfFns) -> Result<Self, EncoderError> {
        let hr = unsafe { (fns.mf_startup)(MF_VERSION, 0) };
        if hr < 0 {
            return Err(EncoderError::UnsupportedDevice(format!(
                "MFStartup failed (0x{:08x})",
                hr as u32
            )));
        }
        Ok(Self { fns })
    }
}

impl Drop for MfSessionGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.fns.mf_shutdown)();
        }
    }
}

pub(crate) struct MfFns {
    _mfplat: Library,
    _ole32: Library,
    pub mf_startup: FnMfStartup,
    pub mf_shutdown: FnMfShutdown,
    pub mft_enum_ex: FnMftEnumEx,
    pub mf_create_media_type: FnMfCreateMediaType,
    pub mf_create_sample: FnMfCreateSample,
    pub mf_create_memory_buffer: FnMfCreateMemoryBuffer,
    pub co_task_mem_free: FnCoTaskMemFree,
    pub co_initialize_ex: FnCoInitializeEx,
    pub co_uninitialize: FnCoUninitialize,
}

pub(crate) type FnSetType =
    unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult;
pub(crate) type FnProcIn = FnSetType;
pub(crate) type FnGetOutInfo =
    unsafe extern "system" fn(*mut c_void, u32, *mut MftOutputStreamInfo) -> HResult;
pub(crate) type FnGetOutAvail =
    unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> HResult;
pub(crate) type FnProcMsg = unsafe extern "system" fn(*mut c_void, u32, usize) -> HResult;
pub(crate) type FnProcOut =
    unsafe extern "system" fn(*mut c_void, u32, u32, *mut MftOutputDataBuffer, *mut u32) -> HResult;
pub(crate) type FnSetCodecVal =
    unsafe extern "system" fn(*mut c_void, *const Guid, *const c_void) -> HResult;
pub(crate) type FnAddBuf = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult;
pub(crate) type FnToContig = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult;
pub(crate) type FnLockBuf =
    unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HResult;
pub(crate) type FnUnlockBuf = unsafe extern "system" fn(*mut c_void) -> HResult;
pub(crate) type FnSetLen = unsafe extern "system" fn(*mut c_void, u32) -> HResult;
pub(crate) type FnSetI64 = unsafe extern "system" fn(*mut c_void, i64) -> HResult;

pub(crate) unsafe fn set_common_video_attrs(
    mt: *mut c_void,
    subtype: &Guid,
    frame_size: u64,
    frame_rate: u64,
) {
    unsafe {
        attr_set_guid(mt, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
        attr_set_guid(mt, &MF_MT_SUBTYPE, subtype);
        attr_set_u32(mt, &MF_MT_INTERLACE_MODE, 2);
        attr_set_u64(mt, &MF_MT_FRAME_SIZE, frame_size);
        attr_set_u64(mt, &MF_MT_FRAME_RATE, frame_rate);
        attr_set_u32(mt, &MF_MT_VIDEO_NOMINAL_RANGE, 1);
        attr_set_u32(mt, &MF_MT_VIDEO_PRIMARIES, 2);
        attr_set_u32(mt, &MF_MT_TRANSFER_FUNCTION, 5);
        attr_set_u32(mt, &MF_MT_YUV_MATRIX, 1);
    }
}

impl MfFns {
    pub(crate) fn load() -> Result<Self, EncoderError> {
        let mfplat = unsafe { Library::new("mfplat.dll") }
            .map_err(|e| EncoderError::LibraryNotFound(format!("mfplat.dll: {e}")))?;
        let ole32 = unsafe { Library::new("ole32.dll") }
            .map_err(|e| EncoderError::LibraryNotFound(format!("ole32.dll: {e}")))?;
        unsafe {
            let mf_startup = *mfplat
                .get::<FnMfStartup>(b"MFStartup\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let mf_shutdown = *mfplat
                .get::<FnMfShutdown>(b"MFShutdown\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let mft_enum_ex = *mfplat
                .get::<FnMftEnumEx>(b"MFTEnumEx\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let mf_create_media_type =
                *mfplat
                    .get::<FnMfCreateMediaType>(b"MFCreateMediaType\0")
                    .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let mf_create_sample = *mfplat
                .get::<FnMfCreateSample>(b"MFCreateSample\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let mf_create_memory_buffer = *mfplat
                .get::<FnMfCreateMemoryBuffer>(b"MFCreateMemoryBuffer\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let co_task_mem_free = *ole32
                .get::<FnCoTaskMemFree>(b"CoTaskMemFree\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let co_initialize_ex = *ole32
                .get::<FnCoInitializeEx>(b"CoInitializeEx\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            let co_uninitialize = *ole32
                .get::<FnCoUninitialize>(b"CoUninitialize\0")
                .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?;
            Ok(Self {
                _mfplat: mfplat,
                _ole32: ole32,
                mf_startup,
                mf_shutdown,
                mft_enum_ex,
                mf_create_media_type,
                mf_create_sample,
                mf_create_memory_buffer,
                co_task_mem_free,
                co_initialize_ex,
                co_uninitialize,
            })
        }
    }

    pub(crate) fn enum_sync_activates(
        &self,
        codec: VideoCodec,
    ) -> Result<Vec<ComPtr>, EncoderError> {
        let out_sub = match codec {
            VideoCodec::H264 => MF_VIDEO_FORMAT_H264,
            VideoCodec::Hevc => MF_VIDEO_FORMAT_HEVC,
            VideoCodec::LosslessZstd => {
                return Err(EncoderError::InvalidConfig(
                    "MediaFoundation does not encode LosslessZstd".to_string(),
                ));
            }
        };
        let in_info = MftRegisterTypeInfo {
            guid_major_type: MF_MEDIA_TYPE_VIDEO,
            guid_subtype: MF_VIDEO_FORMAT_NV12,
        };
        let out_info = MftRegisterTypeInfo {
            guid_major_type: MF_MEDIA_TYPE_VIDEO,
            guid_subtype: out_sub,
        };
        let mut activates: *mut *mut c_void = ptr::null_mut();
        let mut count = 0u32;
        let hr = unsafe {
            (self.mft_enum_ex)(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                &in_info,
                &out_info,
                &mut activates,
                &mut count,
            )
        };
        let mut out = Vec::new();
        if hr >= 0 && !activates.is_null() {
            unsafe {
                for i in 0..count as usize {
                    let act = *activates.add(i);
                    if !act.is_null() {
                        out.push(ComPtr(act));
                    }
                }
            }
        }
        if !activates.is_null() {
            unsafe { (self.co_task_mem_free)(activates as *mut c_void) };
        }
        if out.is_empty() {
            return Err(EncoderError::UnsupportedDevice(
                "no MediaFoundation sync video encoder MFT available".to_string(),
            ));
        }
        Ok(out)
    }

    pub(crate) unsafe fn activate_transform(activate: *mut c_void) -> Option<ComPtr> {
        if activate.is_null() {
            return None;
        }
        unsafe {
            let vt = *(activate as *const *const *const c_void);
            let activate_obj = std::mem::transmute::<
                *const c_void,
                unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult,
            >(*vt.add(33));
            let mut mft = ptr::null_mut();
            if activate_obj(activate, &IID_IMF_TRANSFORM, &mut mft) >= 0 && !mft.is_null() {
                Some(ComPtr(mft))
            } else {
                None
            }
        }
    }
}
