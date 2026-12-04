#![allow(unsafe_code)]

use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VideoCodec, VideoEncoder,
};
use libloading::Library;
use std::ffi::c_void;
use std::ptr;

type HResult = i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MftRegisterTypeInfo {
    guid_major_type: Guid,
    guid_subtype: Guid,
}

#[repr(C)]
struct MftOutputStreamInfo {
    flags: u32,
    size: u32,
    alignment: u32,
}

#[repr(C)]
struct MftOutputDataBuffer {
    stream_id: u32,
    sample: *mut c_void,
    status: u32,
    events: *mut c_void,
}

#[repr(C)]
struct VariantBool {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    val: i16,
    pad: [u16; 3],
}

#[repr(C)]
struct VariantU32 {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    val: u32,
    pad: u32,
}

const MF_VERSION: u32 = 0x0002_0070;
const MFT_ENUM_FLAG_SYNCMFT: u32 = 0x0000_0001;
const MFT_ENUM_FLAG_HARDWARE: u32 = 0x0000_0004;
const MFT_ENUM_FLAG_SORTANDFILTER: u32 = 0x0000_0040;
const MFT_MESSAGE_NOTIFY_BEGIN_STREAMING: u32 = 0x1000_0000;
const MFT_MESSAGE_NOTIFY_START_OF_STREAM: u32 = 0x1000_0003;
const MFT_MESSAGE_NOTIFY_END_STREAMING: u32 = 0x1000_0001;
const MF_E_TRANSFORM_NEED_MORE_INPUT: HResult = 0xC00D_6D72u32 as i32;
const MFT_OUTPUT_STREAM_PROVIDES_SAMPLES: u32 = 0x0000_0100;

const MFT_CATEGORY_VIDEO_ENCODER: Guid = Guid {
    d1: 0xf79e_ac7d,
    d2: 0xe545,
    d3: 0x4387,
    d4: [0xbd, 0xee, 0xd6, 0x47, 0xd7, 0xbd, 0xe4, 0x2a],
};
const IID_IMF_TRANSFORM: Guid = Guid {
    d1: 0xbf94_c121,
    d2: 0x5b05,
    d3: 0x4e6f,
    d4: [0x80, 0x00, 0xba, 0x59, 0x89, 0x61, 0x41, 0x4d],
};
const IID_ICODEC_API: Guid = Guid {
    d1: 0x901d_b4c7,
    d2: 0x31ce,
    d3: 0x41a2,
    d4: [0x85, 0xdc, 0x8f, 0xa0, 0xbf, 0x41, 0xb8, 0xda],
};
const CODECAPI_AV_LOW_LATENCY_MODE: Guid = Guid {
    d1: 0x9c27_891a,
    d2: 0xed7a,
    d3: 0x40e1,
    d4: [0x88, 0xe8, 0xb2, 0x27, 0x27, 0xa0, 0x24, 0xee],
};
const CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME: Guid = Guid {
    d1: 0x398c_1b98,
    d2: 0x8353,
    d3: 0x475a,
    d4: [0x9e, 0xf2, 0x8f, 0x26, 0x5d, 0x26, 0x03, 0x45],
};
const MF_MT_MAJOR_TYPE: Guid = Guid {
    d1: 0x48eb_a18e,
    d2: 0xf8c9,
    d3: 0x4687,
    d4: [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f],
};
const MF_MT_SUBTYPE: Guid = Guid {
    d1: 0xf7e3_4c9a,
    d2: 0x42e8,
    d3: 0x4714,
    d4: [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5],
};
const MF_MT_AVG_BITRATE: Guid = Guid {
    d1: 0x2033_2624,
    d2: 0xfb0d,
    d3: 0x4d9e,
    d4: [0xbd, 0x0d, 0xcb, 0xf6, 0x78, 0x6c, 0x10, 0x2e],
};
const MF_MT_INTERLACE_MODE: Guid = Guid {
    d1: 0xe272_4bb8,
    d2: 0xe676,
    d3: 0x4806,
    d4: [0xb4, 0xb2, 0xa8, 0xd6, 0xef, 0xb4, 0x4c, 0xcd],
};
const MF_MT_FRAME_SIZE: Guid = Guid {
    d1: 0x1652_c33d,
    d2: 0xd6b2,
    d3: 0x4012,
    d4: [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d],
};
const MF_MT_FRAME_RATE: Guid = Guid {
    d1: 0xc459_a2e8,
    d2: 0x3d2c,
    d3: 0x4e44,
    d4: [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0],
};
const MF_MT_VIDEO_NOMINAL_RANGE: Guid = Guid {
    d1: 0xc21b_8ee5,
    d2: 0xb956,
    d3: 0x4071,
    d4: [0x8d, 0xaf, 0x32, 0x5e, 0xdf, 0x5c, 0xab, 0x11],
};
const MF_MT_VIDEO_PRIMARIES: Guid = Guid {
    d1: 0xdbfb_e4d7,
    d2: 0x0740,
    d3: 0x4ee0,
    d4: [0x81, 0x92, 0x85, 0x0a, 0xb0, 0xe2, 0x19, 0x35],
};
const MF_MT_TRANSFER_FUNCTION: Guid = Guid {
    d1: 0x5fb0_fce9,
    d2: 0xbe5c,
    d3: 0x4935,
    d4: [0xa8, 0x11, 0xec, 0x83, 0x8f, 0x8e, 0xed, 0x93],
};
const MF_MT_YUV_MATRIX: Guid = Guid {
    d1: 0x3e23_d450,
    d2: 0x2c75,
    d3: 0x4d25,
    d4: [0xa0, 0x0e, 0xb9, 0x16, 0x70, 0xd1, 0x23, 0x27],
};
const MF_MEDIA_TYPE_VIDEO: Guid = Guid {
    d1: 0x7364_6976,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_NV12: Guid = Guid {
    d1: 0x3231_564e,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_H264: Guid = Guid {
    d1: 0x3436_3248,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};
const MF_VIDEO_FORMAT_HEVC: Guid = Guid {
    d1: 0x4356_4548,
    d2: 0x0000,
    d3: 0x0010,
    d4: [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
};

type FnMfStartup = unsafe extern "system" fn(version: u32, flags: u32) -> HResult;
type FnMfShutdown = unsafe extern "system" fn() -> HResult;
type FnMftEnumEx = unsafe extern "system" fn(
    category: Guid,
    flags: u32,
    input_type: *const MftRegisterTypeInfo,
    output_type: *const MftRegisterTypeInfo,
    activates_out: *mut *mut *mut c_void,
    count_out: *mut u32,
) -> HResult;
type FnMfCreateMediaType = unsafe extern "system" fn(out: *mut *mut c_void) -> HResult;
type FnMfCreateSample = unsafe extern "system" fn(out: *mut *mut c_void) -> HResult;
type FnMfCreateMemoryBuffer =
    unsafe extern "system" fn(max_len: u32, out: *mut *mut c_void) -> HResult;
type FnCoTaskMemFree = unsafe extern "system" fn(pv: *mut c_void);

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let vt = *(obj as *const *const *const c_void);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(*vt.add(2));
        release(obj);
    }
}

unsafe fn com_query_interface(obj: *mut c_void, iid: &Guid) -> *mut c_void {
    let vt = *(obj as *const *const *const c_void);
    let qi: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HResult =
        std::mem::transmute(*vt);
    let mut out = ptr::null_mut();
    if qi(obj, iid, &mut out) >= 0 {
        out
    } else {
        ptr::null_mut()
    }
}

unsafe fn attr_set_guid(obj: *mut c_void, key: &Guid, val: &Guid) -> HResult {
    let vt = *(obj as *const *const *const c_void);
    let f: unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid) -> HResult =
        std::mem::transmute(*vt.add(24));
    f(obj, key, val)
}

unsafe fn attr_set_u32(obj: *mut c_void, key: &Guid, val: u32) -> HResult {
    let vt = *(obj as *const *const *const c_void);
    let f: unsafe extern "system" fn(*mut c_void, *const Guid, u32) -> HResult =
        std::mem::transmute(*vt.add(21));
    f(obj, key, val)
}

unsafe fn attr_set_u64(obj: *mut c_void, key: &Guid, val: u64) -> HResult {
    let vt = *(obj as *const *const *const c_void);
    let f: unsafe extern "system" fn(*mut c_void, *const Guid, u64) -> HResult =
        std::mem::transmute(*vt.add(22));
    f(obj, key, val)
}

struct MfFns {
    _mfplat: Library,
    _ole32: Library,
    mf_startup: FnMfStartup,
    mf_shutdown: FnMfShutdown,
    mft_enum_ex: FnMftEnumEx,
    mf_create_media_type: FnMfCreateMediaType,
    mf_create_sample: FnMfCreateSample,
    mf_create_memory_buffer: FnMfCreateMemoryBuffer,
    co_task_mem_free: FnCoTaskMemFree,
}

impl MfFns {
    fn load() -> Result<Self, EncoderError> {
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
            })
        }
    }

    fn activate_sync_encoder(&self, codec: VideoCodec) -> Result<*mut c_void, EncoderError> {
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
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                &in_info,
                &out_info,
                &mut activates,
                &mut count,
            )
        };
        if hr < 0 || count == 0 || activates.is_null() {
            return Err(EncoderError::UnsupportedDevice(
                "no MediaFoundation hardware/sync video encoder MFT available".to_string(),
            ));
        }

        let mut activated: *mut c_void = ptr::null_mut();
        unsafe {
            for i in 0..count as usize {
                let act = *activates.add(i);
                if act.is_null() {
                    continue;
                }
                if activated.is_null() {
                    let vt = *(act as *const *const *const c_void);
                    let activate_obj: unsafe extern "system" fn(
                        *mut c_void,
                        *const Guid,
                        *mut *mut c_void,
                    ) -> HResult = std::mem::transmute(*vt.add(33));
                    let mut mft = ptr::null_mut();
                    if activate_obj(act, &IID_IMF_TRANSFORM, &mut mft) >= 0 && !mft.is_null() {
                        activated = mft;
                    }
                }
                com_release(act);
            }
            (self.co_task_mem_free)(activates as *mut c_void);
        }
        if activated.is_null() {
            return Err(EncoderError::UnsupportedDevice(
                "failed to activate MediaFoundation video encoder MFT".to_string(),
            ));
        }
        Ok(activated)
    }
}

pub fn probe_mediafoundation_available() -> bool {
    let Ok(fns) = MfFns::load() else {
        return false;
    };
    if unsafe { (fns.mf_startup)(MF_VERSION, 0) } < 0 {
        return false;
    }
    let ok = match fns.activate_sync_encoder(VideoCodec::H264) {
        Ok(mft) => {
            unsafe { com_release(mft) };
            true
        }
        Err(_) => false,
    };
    unsafe { (fns.mf_shutdown)() };
    ok
}

pub struct MediaFoundationEncoder {
    fns: MfFns,
    mft: *mut c_void,
    codec_api: *mut c_void,
    provides_samples: bool,
    out_buf_size: u32,
    config: EncoderConfig,
    frame_index: i64,
    pending_idr: bool,
}

unsafe impl Send for MediaFoundationEncoder {}

impl MediaFoundationEncoder {
    pub fn new(config: EncoderConfig) -> Result<Self, EncoderError> {
        config.validate()?;
        let fns = MfFns::load()?;
        let hr = unsafe { (fns.mf_startup)(MF_VERSION, 0) };
        if hr < 0 {
            return Err(EncoderError::UnsupportedDevice(format!(
                "MFStartup failed (0x{:08x})",
                hr as u32
            )));
        }
        let mft = match fns.activate_sync_encoder(config.codec) {
            Ok(m) => m,
            Err(e) => {
                unsafe { (fns.mf_shutdown)() };
                return Err(e);
            }
        };

        let out_sub = match config.codec {
            VideoCodec::H264 => MF_VIDEO_FORMAT_H264,
            VideoCodec::Hevc => MF_VIDEO_FORMAT_HEVC,
            VideoCodec::LosslessZstd => unreachable!(),
        };
        let frame_size = (u64::from(config.width) << 32) | u64::from(config.height);
        let frame_rate = (u64::from(config.fps) << 32) | 1u64;

        let setup_res = unsafe {
            let mut out_type = ptr::null_mut();
            let mut in_type = ptr::null_mut();
            if (fns.mf_create_media_type)(&mut out_type) < 0
                || (fns.mf_create_media_type)(&mut in_type) < 0
            {
                com_release(out_type);
                com_release(in_type);
                return Err(EncoderError::EncodeFailed(
                    "MFCreateMediaType failed".to_string(),
                ));
            }
            attr_set_guid(out_type, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
            attr_set_guid(out_type, &MF_MT_SUBTYPE, &out_sub);
            attr_set_u32(out_type, &MF_MT_AVG_BITRATE, config.bitrate_bps);
            attr_set_u32(out_type, &MF_MT_INTERLACE_MODE, 2);
            attr_set_u64(out_type, &MF_MT_FRAME_SIZE, frame_size);
            attr_set_u64(out_type, &MF_MT_FRAME_RATE, frame_rate);
            attr_set_u32(out_type, &MF_MT_VIDEO_NOMINAL_RANGE, 1);
            attr_set_u32(out_type, &MF_MT_VIDEO_PRIMARIES, 2);
            attr_set_u32(out_type, &MF_MT_TRANSFER_FUNCTION, 5);
            attr_set_u32(out_type, &MF_MT_YUV_MATRIX, 1);

            attr_set_guid(in_type, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
            attr_set_guid(in_type, &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_NV12);
            attr_set_u32(in_type, &MF_MT_INTERLACE_MODE, 2);
            attr_set_u64(in_type, &MF_MT_FRAME_SIZE, frame_size);
            attr_set_u64(in_type, &MF_MT_FRAME_RATE, frame_rate);
            attr_set_u32(in_type, &MF_MT_VIDEO_NOMINAL_RANGE, 1);
            attr_set_u32(in_type, &MF_MT_VIDEO_PRIMARIES, 2);
            attr_set_u32(in_type, &MF_MT_TRANSFER_FUNCTION, 5);
            attr_set_u32(in_type, &MF_MT_YUV_MATRIX, 1);

            let vt = *(mft as *const *const *const c_void);
            let set_out: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
                std::mem::transmute(*vt.add(16));
            let set_in: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
                std::mem::transmute(*vt.add(15));
            let get_out_info: unsafe extern "system" fn(
                *mut c_void,
                u32,
                *mut MftOutputStreamInfo,
            ) -> HResult = std::mem::transmute(*vt.add(7));
            let proc_msg: unsafe extern "system" fn(*mut c_void, u32, usize) -> HResult =
                std::mem::transmute(*vt.add(23));

            let hr1 = set_out(mft, 0, out_type, 0);
            let hr2 = if hr1 >= 0 {
                set_in(mft, 0, in_type, 0)
            } else {
                hr1
            };
            com_release(out_type);
            com_release(in_type);
            if hr2 < 0 {
                Err(EncoderError::UnsupportedDevice(format!(
                    "IMFTransform type negotiation failed (0x{:08x})",
                    hr2 as u32
                )))
            } else {
                let codec_api = com_query_interface(mft, &IID_ICODEC_API);
                if !codec_api.is_null() {
                    let api_vt = *(codec_api as *const *const *const c_void);
                    let set_val: unsafe extern "system" fn(
                        *mut c_void,
                        *const Guid,
                        *const c_void,
                    ) -> HResult = std::mem::transmute(*api_vt.add(9));
                    let low_lat = VariantBool {
                        vt: 11,
                        r1: 0,
                        r2: 0,
                        r3: 0,
                        val: -1,
                        pad: [0; 3],
                    };
                    let _ = set_val(
                        codec_api,
                        &CODECAPI_AV_LOW_LATENCY_MODE,
                        (&low_lat as *const VariantBool) as *const c_void,
                    );
                }
                let mut info = MftOutputStreamInfo {
                    flags: 0,
                    size: 0,
                    alignment: 0,
                };
                let _ = get_out_info(mft, 0, &mut info);
                let _ = proc_msg(mft, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
                let _ = proc_msg(mft, MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
                Ok((
                    codec_api,
                    (info.flags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES) != 0,
                    info.size.max(config.width * config.height * 3 / 2),
                ))
            }
        };

        let (codec_api, provides_samples, out_buf_size) = match setup_res {
            Ok(v) => v,
            Err(e) => {
                unsafe {
                    com_release(mft);
                    (fns.mf_shutdown)();
                }
                return Err(e);
            }
        };

        Ok(Self {
            fns,
            mft,
            codec_api,
            provides_samples,
            out_buf_size,
            config,
            frame_index: 0,
            pending_idr: true,
        })
    }
}

impl Drop for MediaFoundationEncoder {
    fn drop(&mut self) {
        unsafe {
            if !self.mft.is_null() {
                let vt = *(self.mft as *const *const *const c_void);
                let proc_msg: unsafe extern "system" fn(*mut c_void, u32, usize) -> HResult =
                    std::mem::transmute(*vt.add(23));
                let _ = proc_msg(self.mft, MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            }
            com_release(self.codec_api);
            com_release(self.mft);
            (self.fns.mf_shutdown)();
        }
    }
}

impl VideoEncoder for MediaFoundationEncoder {
    fn backend(&self) -> EncoderBackendKind {
        EncoderBackendKind::MediaFoundation
    }

    fn codec(&self) -> VideoCodec {
        self.config.codec
    }

    fn encode_nv12(&mut self, nv12: &[u8], force_idr: bool) -> Result<EncodedPacket, EncoderError> {
        let expected = (self.config.width as usize) * (self.config.height as usize) * 3 / 2;
        if nv12.len() < expected {
            return Err(EncoderError::InvalidConfig(
                "nv12 buffer smaller than width*height*3/2".to_string(),
            ));
        }

        let is_idr = force_idr || self.pending_idr || self.frame_index == 0;
        let dur = 10_000_000i64 / i64::from(self.config.fps.max(1));
        let pts = self.frame_index * dur;

        let data = unsafe {
            if is_idr && !self.codec_api.is_null() {
                let api_vt = *(self.codec_api as *const *const *const c_void);
                let set_val: unsafe extern "system" fn(
                    *mut c_void,
                    *const Guid,
                    *const c_void,
                ) -> HResult = std::mem::transmute(*api_vt.add(9));
                let one = VariantU32 {
                    vt: 19,
                    r1: 0,
                    r2: 0,
                    r3: 0,
                    val: 1,
                    pad: 0,
                };
                let _ = set_val(
                    self.codec_api,
                    &CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME,
                    (&one as *const VariantU32) as *const c_void,
                );
            }

            let mut sample = ptr::null_mut();
            let mut buf = ptr::null_mut();
            if (self.fns.mf_create_sample)(&mut sample) < 0
                || (self.fns.mf_create_memory_buffer)(expected as u32, &mut buf) < 0
            {
                com_release(buf);
                com_release(sample);
                return Err(EncoderError::EncodeFailed(
                    "failed to create input IMFSample/IMFMediaBuffer".to_string(),
                ));
            }
            let bvt = *(buf as *const *const *const c_void);
            let lock: unsafe extern "system" fn(
                *mut c_void,
                *mut *mut u8,
                *mut u32,
                *mut u32,
            ) -> HResult = std::mem::transmute(*bvt.add(3));
            let unlock: unsafe extern "system" fn(*mut c_void) -> HResult =
                std::mem::transmute(*bvt.add(4));
            let set_len: unsafe extern "system" fn(*mut c_void, u32) -> HResult =
                std::mem::transmute(*bvt.add(6));

            let mut dst: *mut u8 = ptr::null_mut();
            if lock(buf, &mut dst, ptr::null_mut(), ptr::null_mut()) >= 0 && !dst.is_null() {
                ptr::copy_nonoverlapping(nv12.as_ptr(), dst, expected);
                let _ = unlock(buf);
                let _ = set_len(buf, expected as u32);
            }

            let svt = *(sample as *const *const *const c_void);
            let add_buf: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult =
                std::mem::transmute(*svt.add(42));
            let set_time: unsafe extern "system" fn(*mut c_void, i64) -> HResult =
                std::mem::transmute(*svt.add(36));
            let set_dur: unsafe extern "system" fn(*mut c_void, i64) -> HResult =
                std::mem::transmute(*svt.add(38));
            let _ = add_buf(sample, buf);
            let _ = set_time(sample, pts);
            let _ = set_dur(sample, dur);
            com_release(buf);

            let mvt = *(self.mft as *const *const *const c_void);
            let proc_in: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
                std::mem::transmute(*mvt.add(24));
            let proc_out: unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                *mut MftOutputDataBuffer,
                *mut u32,
            ) -> HResult = std::mem::transmute(*mvt.add(25));

            let hr_in = proc_in(self.mft, 0, sample, 0);
            com_release(sample);
            if hr_in < 0 {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::ProcessInput failed (0x{:08x})",
                    hr_in as u32
                )));
            }

            let mut out_sample = ptr::null_mut();
            if !self.provides_samples {
                let mut obuf = ptr::null_mut();
                if (self.fns.mf_create_sample)(&mut out_sample) >= 0
                    && (self.fns.mf_create_memory_buffer)(self.out_buf_size, &mut obuf) >= 0
                {
                    let osvt = *(out_sample as *const *const *const c_void);
                    let oadd: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult =
                        std::mem::transmute(*osvt.add(42));
                    let _ = oadd(out_sample, obuf);
                }
                com_release(obuf);
            }
            let mut odb = MftOutputDataBuffer {
                stream_id: 0,
                sample: out_sample,
                status: 0,
                events: ptr::null_mut(),
            };
            let mut status = 0u32;
            let hr_out = proc_out(self.mft, 0, 1, &mut odb, &mut status);
            let mut bytes = Vec::new();
            if hr_out >= 0 && !odb.sample.is_null() {
                let osvt = *(odb.sample as *const *const *const c_void);
                let to_contig: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult =
                    std::mem::transmute(*osvt.add(41));
                let mut cbuf = ptr::null_mut();
                if to_contig(odb.sample, &mut cbuf) >= 0 && !cbuf.is_null() {
                    let cbvt = *(cbuf as *const *const *const c_void);
                    let clock: unsafe extern "system" fn(
                        *mut c_void,
                        *mut *mut u8,
                        *mut u32,
                        *mut u32,
                    ) -> HResult = std::mem::transmute(*cbvt.add(3));
                    let cunlock: unsafe extern "system" fn(*mut c_void) -> HResult =
                        std::mem::transmute(*cbvt.add(4));
                    let mut ptr_out: *mut u8 = ptr::null_mut();
                    let mut cur_len = 0u32;
                    if clock(cbuf, &mut ptr_out, ptr::null_mut(), &mut cur_len) >= 0
                        && !ptr_out.is_null()
                    {
                        bytes.extend_from_slice(std::slice::from_raw_parts(
                            ptr_out,
                            cur_len as usize,
                        ));
                        let _ = cunlock(cbuf);
                    }
                    com_release(cbuf);
                }
            }
            com_release(odb.events);
            com_release(odb.sample);
            if hr_out < 0 && hr_out != MF_E_TRANSFORM_NEED_MORE_INPUT {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::ProcessOutput failed (0x{:08x})",
                    hr_out as u32
                )));
            }
            bytes
        };

        if is_idr {
            self.pending_idr = false;
        }
        self.frame_index += 1;
        Ok(EncodedPacket {
            data,
            is_keyframe: is_idr,
            codec: self.config.codec,
            backend: EncoderBackendKind::MediaFoundation,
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
