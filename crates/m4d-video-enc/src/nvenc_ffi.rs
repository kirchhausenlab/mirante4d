#![allow(unsafe_code)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(dead_code)]

use std::ffi::c_void;

pub type CUresult = i32;
pub type CUdevice = i32;
pub type CUcontext = *mut c_void;
pub type NvencStatus = i32;

pub const CUDA_SUCCESS: CUresult = 0;

pub const NV_ENC_SUCCESS: NvencStatus = 0;
pub const NV_ENC_ERR_NO_ENCODE_DEVICE: NvencStatus = 1;
pub const NV_ENC_ERR_UNSUPPORTED_DEVICE: NvencStatus = 2;
pub const NV_ENC_ERR_INVALID_ENCODERDEVICE: NvencStatus = 3;
pub const NV_ENC_ERR_INVALID_DEVICE: NvencStatus = 4;
pub const NV_ENC_ERR_DEVICE_NOT_EXIST: NvencStatus = 5;
pub const NV_ENC_ERR_INVALID_PTR: NvencStatus = 6;
pub const NV_ENC_ERR_INVALID_EVENT: NvencStatus = 7;
pub const NV_ENC_ERR_INVALID_PARAM: NvencStatus = 8;
pub const NV_ENC_ERR_INVALID_CALL: NvencStatus = 9;
pub const NV_ENC_ERR_OUT_OF_MEMORY: NvencStatus = 10;
pub const NV_ENC_ERR_ENCODER_NOT_INITIALIZED: NvencStatus = 11;
pub const NV_ENC_ERR_UNSUPPORTED_PARAM: NvencStatus = 12;
pub const NV_ENC_ERR_LOCK_BUSY: NvencStatus = 13;
pub const NV_ENC_ERR_NOT_ENOUGH_BUFFER: NvencStatus = 14;
pub const NV_ENC_ERR_INVALID_VERSION: NvencStatus = 15;
pub const NV_ENC_ERR_NEED_MORE_INPUT: NvencStatus = 17;
pub const NV_ENC_ERR_ENCODER_BUSY: NvencStatus = 18;

pub const NV_ENC_DEVICE_TYPE_CUDA: u32 = 1;
pub const NV_ENC_BUFFER_FORMAT_NV12: u32 = 0x0000_0001;
pub const NV_ENC_PIC_STRUCT_FRAME: u32 = 0x01;
pub const NV_ENC_PIC_TYPE_P: u32 = 0x0;
pub const NV_ENC_PIC_TYPE_IDR: u32 = 0x3;
pub const NV_ENC_PIC_FLAG_FORCEIDR: u32 = 0x2;
pub const NV_ENC_PIC_FLAG_OUTPUT_SPSPPS: u32 = 0x4;
pub const NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY: u32 = 3;
pub const NV_ENC_PARAMS_RC_CBR: u32 = 0x02;
pub const NV_ENC_INFINITE_GOPLENGTH: u32 = 0xFFFF_FFFF;

pub const NVENCAPI_VERSION_12_0: u32 = 12;
pub const NVENCAPI_VERSION_11_1: u32 = 11 | (1 << 24);

pub const fn nvenc_struct_version(ver: u32, api_version: u32) -> u32 {
    api_version | (ver << 16) | (0x7 << 28)
}

pub const fn nvenc_struct_version_ex(ver: u32, api_version: u32) -> u32 {
    nvenc_struct_version(ver, api_version) | (1 << 31)
}

pub const fn nvenc_config_ver(api_version: u32) -> u32 {
    let v = if api_version == NVENCAPI_VERSION_12_0 {
        8
    } else {
        7
    };
    nvenc_struct_version_ex(v, api_version)
}

pub const fn nvenc_lock_bitstream_ver(api_version: u32) -> u32 {
    let v = if api_version == NVENCAPI_VERSION_12_0 {
        2
    } else {
        1
    };
    nvenc_struct_version(v, api_version)
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub const NV_ENC_CODEC_H264_GUID: Guid = Guid {
    data1: 0x6bc82762,
    data2: 0x4e63,
    data3: 0x4ca4,
    data4: [0xaa, 0x85, 0x1e, 0x50, 0xf3, 0x21, 0xf6, 0xbf],
};

pub const NV_ENC_CODEC_HEVC_GUID: Guid = Guid {
    data1: 0x790cdc88,
    data2: 0x4522,
    data3: 0x4d7b,
    data4: [0x94, 0x25, 0xbd, 0xa9, 0x97, 0x5f, 0x76, 0x03],
};

pub const NV_ENC_PRESET_P1_GUID: Guid = Guid {
    data1: 0xfc0a8d3e,
    data2: 0x45f8,
    data3: 0x4cf8,
    data4: [0x80, 0xc7, 0x29, 0x88, 0x71, 0x59, 0x0e, 0xbf],
};

pub const NV_ENC_PRESET_P3_GUID: Guid = Guid {
    data1: 0x36850110,
    data2: 0x3a07,
    data3: 0x441f,
    data4: [0x94, 0xd5, 0x36, 0x70, 0x63, 0x1f, 0x91, 0xf6],
};

pub const NV_ENC_H264_PROFILE_HIGH_GUID: Guid = Guid {
    data1: 0xe7cbc309,
    data2: 0x4f7a,
    data3: 0x4b89,
    data4: [0xaf, 0x2a, 0xd5, 0x37, 0xc9, 0x2b, 0xe3, 0x10],
};

pub const NV_ENC_HEVC_PROFILE_MAIN_GUID: Guid = Guid {
    data1: 0xb514c39a,
    data2: 0xb55b,
    data3: 0x40fa,
    data4: [0x87, 0x8f, 0xf1, 0x25, 0x3b, 0x4d, 0xfd, 0xec],
};

#[repr(C)]
pub struct NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS {
    pub version: u32,
    pub deviceType: u32,
    pub device: *mut c_void,
    pub reserved: *mut c_void,
    pub apiVersion: u32,
    pub reserved1: [u32; 253],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENC_QP {
    pub qpInterP: u32,
    pub qpInterB: u32,
    pub qpIntra: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENC_RC_PARAMS {
    pub version: u32,
    pub rateControlMode: u32,
    pub constQP: NV_ENC_QP,
    pub averageBitRate: u32,
    pub maxBitRate: u32,
    pub vbvBufferSize: u32,
    pub vbvInitialDelay: u32,
    pub bitfields: u32,
    pub minQP: NV_ENC_QP,
    pub maxQP: NV_ENC_QP,
    pub initialRCQP: NV_ENC_QP,
    pub temporallayerIdxMask: u32,
    pub temporalLayerQP: [u8; 8],
    pub targetQuality: u8,
    pub targetQualityLSB: u8,
    pub lookaheadDepth: u16,
    pub lowDelayKeyFrameScale: u8,
    pub yDcQPIndexOffset: i8,
    pub uDcQPIndexOffset: i8,
    pub vDcQPIndexOffset: i8,
    pub qpMapMode: u32,
    pub multiPass: u32,
    pub alphaLayerBitrateRatio: u32,
    pub cbQPIndexOffset: i8,
    pub crQPIndexOffset: i8,
    pub reserved2: u16,
    pub reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENC_CONFIG_H264_VUI_PARAMETERS {
    pub overscanInfoPresentFlag: u32,
    pub overscanInfo: u32,
    pub videoSignalTypePresentFlag: u32,
    pub videoFormat: u32,
    pub videoFullRangeFlag: u32,
    pub colourDescriptionPresentFlag: u32,
    pub colourPrimaries: u32,
    pub transferCharacteristics: u32,
    pub colourMatrix: u32,
    pub chromaSampleLocationFlag: u32,
    pub chromaSampleLocationTop: u32,
    pub chromaSampleLocationBot: u32,
    pub bitstreamRestrictionFlag: u32,
    pub reserved: [u32; 15],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENC_CONFIG_H264 {
    pub bitfields: u32,
    pub level: u32,
    pub idrPeriod: u32,
    pub separateColourPlaneFlag: u32,
    pub disableDeblockingFilterIDC: u32,
    pub numTemporalLayers: u32,
    pub spsId: u32,
    pub ppsId: u32,
    pub adaptiveTransformMode: u32,
    pub fmoMode: u32,
    pub bdirectMode: u32,
    pub entropyCodingMode: u32,
    pub stereoMode: u32,
    pub intraRefreshPeriod: u32,
    pub intraRefreshCnt: u32,
    pub maxNumRefFrames: u32,
    pub sliceMode: u32,
    pub sliceModeData: u32,
    pub h264VUIParameters: NV_ENC_CONFIG_H264_VUI_PARAMETERS,
    pub ltrNumFrames: u32,
    pub ltrTrustMode: u32,
    pub chromaFormatIDC: u32,
    pub maxTemporalLayers: u32,
    pub useBFramesAsRef: u32,
    pub numRefL0: u32,
    pub numRefL1: u32,
    pub reserved1: [u32; 267],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENC_CONFIG_HEVC {
    pub level: u32,
    pub tier: u32,
    pub minCUSize: u32,
    pub maxCUSize: u32,
    pub bitfields: u32,
    pub idrPeriod: u32,
    pub intraRefreshPeriod: u32,
    pub intraRefreshCnt: u32,
    pub maxNumRefFramesInDPB: u32,
    pub ltrNumFrames: u32,
    pub vpsId: u32,
    pub spsId: u32,
    pub ppsId: u32,
    pub sliceMode: u32,
    pub sliceModeData: u32,
    pub maxTemporalLayersMinus1: u32,
    pub hevcVUIParameters: NV_ENC_CONFIG_H264_VUI_PARAMETERS,
    pub ltrTrustMode: u32,
    pub useBFramesAsRef: u32,
    pub numRefL0: u32,
    pub numRefL1: u32,
    pub reserved1: [u32; 214],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union NV_ENC_CODEC_CONFIG {
    pub h264Config: NV_ENC_CONFIG_H264,
    pub hevcConfig: NV_ENC_CONFIG_HEVC,
    pub reserved: [u32; 320],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENC_CONFIG {
    pub version: u32,
    pub profileGuid: Guid,
    pub gopLength: u32,
    pub frameIntervalP: i32,
    pub monoChromeEncoding: u32,
    pub frameFieldMode: u32,
    pub mvPrecision: u32,
    pub rcParams: NV_ENC_RC_PARAMS,
    pub encodeCodecConfig: NV_ENC_CODEC_CONFIG,
    pub reserved: [u32; 278],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct NV_ENC_PRESET_CONFIG {
    pub version: u32,
    pub presetCfg: NV_ENC_CONFIG,
    pub reserved1: [u32; 255],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct NV_ENC_INITIALIZE_PARAMS {
    pub version: u32,
    pub encodeGuid: Guid,
    pub presetGuid: Guid,
    pub encodeWidth: u32,
    pub encodeHeight: u32,
    pub darWidth: u32,
    pub darHeight: u32,
    pub frameRateNum: u32,
    pub frameRateDen: u32,
    pub enableEncodeAsync: u32,
    pub enablePTD: u32,
    pub bitfields: u32,
    pub privDataSize: u32,
    pub privData: *mut c_void,
    pub encodeConfig: *mut NV_ENC_CONFIG,
    pub maxEncodeWidth: u32,
    pub maxEncodeHeight: u32,
    pub maxMEHintCountsPerBlock: [u32; 2],
    pub tuningInfo: u32,
    pub bufferFormat: u32,
    pub numStateBuffers: u32,
    pub outputStatsLevel: u32,
    pub reserved: [u32; 284],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct NV_ENC_RECONFIGURE_PARAMS {
    pub version: u32,
    pub reInitEncodeParams: NV_ENC_INITIALIZE_PARAMS,
    pub bitfields: u32,
}

#[repr(C)]
pub struct NV_ENC_CREATE_INPUT_BUFFER {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub memoryHeap: u32,
    pub bufferFmt: u32,
    pub reserved: u32,
    pub inputBuffer: *mut c_void,
    pub pSysMemBuffer: *mut c_void,
    pub reserved1: [u32; 57],
    pub reserved2: [*mut c_void; 63],
}

#[repr(C)]
pub struct NV_ENC_LOCK_INPUT_BUFFER {
    pub version: u32,
    pub bitfields: u32,
    pub inputBuffer: *mut c_void,
    pub bufferDataPtr: *mut c_void,
    pub pitch: u32,
    pub reserved1: [u32; 251],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct NV_ENC_CREATE_BITSTREAM_BUFFER {
    pub version: u32,
    pub size: u32,
    pub memoryHeap: u32,
    pub reserved: u32,
    pub bitstreamBuffer: *mut c_void,
    pub bitstreamBufferPtr: *mut c_void,
    pub reserved1: [u32; 58],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct NV_ENC_LOCK_BITSTREAM {
    pub version: u32,
    pub bitfields: u32,
    pub outputBitstream: *mut c_void,
    pub sliceOffsets: *mut u32,
    pub frameIdx: u32,
    pub hwEncodeStatus: u32,
    pub numSlices: u32,
    pub bitstreamSizeInBytes: u32,
    pub outputTimeStamp: u64,
    pub outputDuration: u64,
    pub bitstreamBufferPtr: *mut c_void,
    pub pictureType: u32,
    pub pictureStruct: u32,
    pub frameAvgQP: u32,
    pub frameSatd: u32,
    pub ltrFrameIdx: u32,
    pub ltrFrameBitmap: u32,
    pub temporalId: u32,
    pub reserved: [u32; 12],
    pub intraMBCount: u32,
    pub interMBCount: u32,
    pub averageMVX: i32,
    pub averageMVY: i32,
    pub alphaLayerSizeInBytes: u32,
    pub reserved1: [u32; 218],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NV_ENC_PIC_PARAMS_H264 {
    pub displayPOCSyntax: u32,
    pub refPicFlag: u32,
    pub colourPlaneId: u32,
    pub forceIntraRefreshWithFrameCnt: u32,
    pub bitfields: u32,
    pub sliceTypeData: *mut u8,
    pub sliceTypeArrayCnt: u32,
    pub seiPayloadArrayCnt: u32,
    pub seiPayloadArray: *mut c_void,
    pub sliceMode: u32,
    pub sliceModeData: u32,
    pub ltrMarkFrameIdx: u32,
    pub ltrUseFrameBitmap: u32,
    pub ltrUsageMode: u32,
    pub forceIntraSliceCount: u32,
    pub forceIntraSliceIdx: *mut u32,
    pub h264ExtPicParams: [u32; 32],
    pub reserved: [u32; 213],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union NV_ENC_CODEC_PIC_PARAMS {
    pub h264PicParams: NV_ENC_PIC_PARAMS_H264,
    pub reserved: [u32; 256],
}

#[repr(C)]
pub struct NV_ENC_PIC_PARAMS {
    pub version: u32,
    pub inputWidth: u32,
    pub inputHeight: u32,
    pub inputPitch: u32,
    pub encodePicFlags: u32,
    pub frameIdx: u32,
    pub inputTimeStamp: u64,
    pub inputDuration: u64,
    pub inputBuffer: *mut c_void,
    pub outputBitstream: *mut c_void,
    pub completionEvent: *mut c_void,
    pub bufferFmt: u32,
    pub pictureStruct: u32,
    pub pictureType: u32,
    pub codecPicParams: NV_ENC_CODEC_PIC_PARAMS,
    pub meHintCountsPerBlock: [u32; 2],
    pub meExternalHints: *mut c_void,
    pub reserved1: [u32; 6],
    pub reserved2: [*mut c_void; 2],
    pub qpDeltaMap: *mut i8,
    pub qpDeltaMapSize: u32,
    pub reservedBitFields: u32,
    pub meHintRefPicDist: [u16; 2],
    pub alphaBuffer: *mut c_void,
    pub meExternalSbHints: *mut c_void,
    pub meSbHintsCount: u32,
    pub stateBufferIdx: u32,
    pub outputReconBuffer: *mut c_void,
    pub reserved3: [u32; 284],
    pub reserved4: [*mut c_void; 57],
}

#[repr(C)]
pub struct NV_ENCODE_API_FUNCTION_LIST {
    pub version: u32,
    pub reserved: u32,
    pub nvEncOpenEncodeSession: *mut c_void,
    pub nvEncGetEncodeGuidCount: *mut c_void,
    pub nvEncGetEncodeProfileGuidCount: *mut c_void,
    pub nvEncGetEncodeProfileGuids: *mut c_void,
    pub nvEncGetEncodeGuids: *mut c_void,
    pub nvEncGetInputFormatCount: *mut c_void,
    pub nvEncGetInputFormats: *mut c_void,
    pub nvEncGetEncodeCaps: *mut c_void,
    pub nvEncGetEncodePresetCount: *mut c_void,
    pub nvEncGetEncodePresetGuids: *mut c_void,
    pub nvEncGetEncodePresetConfig: *mut c_void,
    pub nvEncInitializeEncoder: Option<
        unsafe extern "system" fn(*mut c_void, *mut NV_ENC_INITIALIZE_PARAMS) -> NvencStatus,
    >,
    pub nvEncCreateInputBuffer: Option<
        unsafe extern "system" fn(*mut c_void, *mut NV_ENC_CREATE_INPUT_BUFFER) -> NvencStatus,
    >,
    pub nvEncDestroyInputBuffer:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvencStatus>,
    pub nvEncCreateBitstreamBuffer: Option<
        unsafe extern "system" fn(*mut c_void, *mut NV_ENC_CREATE_BITSTREAM_BUFFER) -> NvencStatus,
    >,
    pub nvEncDestroyBitstreamBuffer:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvencStatus>,
    pub nvEncEncodePicture:
        Option<unsafe extern "system" fn(*mut c_void, *mut NV_ENC_PIC_PARAMS) -> NvencStatus>,
    pub nvEncLockBitstream:
        Option<unsafe extern "system" fn(*mut c_void, *mut NV_ENC_LOCK_BITSTREAM) -> NvencStatus>,
    pub nvEncUnlockBitstream:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvencStatus>,
    pub nvEncLockInputBuffer: Option<
        unsafe extern "system" fn(*mut c_void, *mut NV_ENC_LOCK_INPUT_BUFFER) -> NvencStatus,
    >,
    pub nvEncUnlockInputBuffer:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvencStatus>,
    pub nvEncGetEncodeStats: *mut c_void,
    pub nvEncGetSequenceParams: *mut c_void,
    pub nvEncRegisterAsyncEvent: *mut c_void,
    pub nvEncUnregisterAsyncEvent: *mut c_void,
    pub nvEncMapInputResource: *mut c_void,
    pub nvEncUnmapInputResource: *mut c_void,
    pub nvEncDestroyEncoder: Option<unsafe extern "system" fn(*mut c_void) -> NvencStatus>,
    pub nvEncInvalidateRefFrames: *mut c_void,
    pub nvEncOpenEncodeSessionEx: Option<
        unsafe extern "system" fn(
            *mut NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS,
            *mut *mut c_void,
        ) -> NvencStatus,
    >,
    pub nvEncRegisterResource: *mut c_void,
    pub nvEncUnregisterResource: *mut c_void,
    pub nvEncReconfigureEncoder: Option<
        unsafe extern "system" fn(*mut c_void, *mut NV_ENC_RECONFIGURE_PARAMS) -> NvencStatus,
    >,
    pub reserved1: *mut c_void,
    pub nvEncCreateMVBuffer: *mut c_void,
    pub nvEncDestroyMVBuffer: *mut c_void,
    pub nvEncRunMotionEstimationOnly: *mut c_void,
    pub nvEncGetLastErrorString: Option<unsafe extern "system" fn(*mut c_void) -> *const i8>,
    pub nvEncSetIOCudaStreams: *mut c_void,
    pub nvEncGetEncodePresetConfigEx: Option<
        unsafe extern "system" fn(
            *mut c_void,
            Guid,
            Guid,
            u32,
            *mut NV_ENC_PRESET_CONFIG,
        ) -> NvencStatus,
    >,
    pub nvEncGetSequenceParamEx: *mut c_void,
    pub reserved2: [*mut c_void; 279],
}

pub type CuInitFn = unsafe extern "system" fn(u32) -> CUresult;
pub type CuDeviceGetCountFn = unsafe extern "system" fn(*mut i32) -> CUresult;
pub type CuDeviceGetFn = unsafe extern "system" fn(*mut CUdevice, i32) -> CUresult;
pub type CuDevicePrimaryCtxRetainFn =
    unsafe extern "system" fn(*mut CUcontext, CUdevice) -> CUresult;
pub type CuDevicePrimaryCtxReleaseFn = unsafe extern "system" fn(CUdevice) -> CUresult;
pub type CuCtxSetCurrentFn = unsafe extern "system" fn(CUcontext) -> CUresult;

pub type NvEncodeAPIGetMaxSupportedVersionFn = unsafe extern "system" fn(*mut u32) -> NvencStatus;
pub type NvEncodeAPICreateInstanceFn =
    unsafe extern "system" fn(*mut NV_ENCODE_API_FUNCTION_LIST) -> NvencStatus;

pub struct CudaApi {
    pub _lib: libloading::Library,
    pub cu_init: CuInitFn,
    pub cu_device_get_count: CuDeviceGetCountFn,
    pub cu_device_get: CuDeviceGetFn,
    pub cu_primary_ctx_retain: CuDevicePrimaryCtxRetainFn,
    pub cu_primary_ctx_release: CuDevicePrimaryCtxReleaseFn,
    pub cu_ctx_set_current: CuCtxSetCurrentFn,
}

impl CudaApi {
    pub fn load() -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        const LIB_NAMES: &[&str] = &["libcuda.so.1", "libcuda.so"];
        #[cfg(target_os = "windows")]
        const LIB_NAMES: &[&str] = &["nvcuda.dll"];

        let mut last_err = String::new();
        for name in LIB_NAMES {
            match unsafe { libloading::Library::new(name) } {
                Ok(lib) => {
                    let cu_init =
                        *unsafe { lib.get::<CuInitFn>(b"cuInit\0") }.map_err(|e| e.to_string())?;
                    let cu_device_get_count =
                        *unsafe { lib.get::<CuDeviceGetCountFn>(b"cuDeviceGetCount\0") }
                            .map_err(|e| e.to_string())?;
                    let cu_device_get = *unsafe { lib.get::<CuDeviceGetFn>(b"cuDeviceGet\0") }
                        .map_err(|e| e.to_string())?;
                    let cu_primary_ctx_retain = *unsafe {
                        lib.get::<CuDevicePrimaryCtxRetainFn>(b"cuDevicePrimaryCtxRetain\0")
                    }
                    .map_err(|e| e.to_string())?;
                    let cu_primary_ctx_release = *unsafe {
                        lib.get::<CuDevicePrimaryCtxReleaseFn>(b"cuDevicePrimaryCtxRelease\0")
                    }
                    .map_err(|e| e.to_string())?;
                    let cu_ctx_set_current =
                        *unsafe { lib.get::<CuCtxSetCurrentFn>(b"cuCtxSetCurrent\0") }
                            .map_err(|e| e.to_string())?;
                    return Ok(Self {
                        _lib: lib,
                        cu_init,
                        cu_device_get_count,
                        cu_device_get,
                        cu_primary_ctx_retain,
                        cu_primary_ctx_release,
                        cu_ctx_set_current,
                    });
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(last_err)
    }
}

pub struct NvencApi {
    pub _lib: libloading::Library,
    pub api_version: u32,
    pub max_driver_version: u32,
    pub fns: Box<NV_ENCODE_API_FUNCTION_LIST>,
}

impl NvencApi {
    pub fn load() -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        const LIB_NAMES: &[&str] = &["libnvidia-encode.so.1", "libnvidia-encode.so"];
        #[cfg(target_os = "windows")]
        const LIB_NAMES: &[&str] = &["nvEncodeAPI64.dll"];

        let mut last_err = String::new();
        for name in LIB_NAMES {
            match unsafe { libloading::Library::new(name) } {
                Ok(lib) => {
                    let get_max = *unsafe {
                        lib.get::<NvEncodeAPIGetMaxSupportedVersionFn>(
                            b"NvEncodeAPIGetMaxSupportedVersion\0",
                        )
                    }
                    .map_err(|e| e.to_string())?;
                    let create_inst = *unsafe {
                        lib.get::<NvEncodeAPICreateInstanceFn>(b"NvEncodeAPICreateInstance\0")
                    }
                    .map_err(|e| e.to_string())?;

                    let mut max_ver = 0u32;
                    let st = unsafe { get_max(&mut max_ver) };
                    if st != NV_ENC_SUCCESS {
                        return Err(format!("NvEncodeAPIGetMaxSupportedVersion failed: {st}"));
                    }

                    for &candidate in &[NVENCAPI_VERSION_12_0, NVENCAPI_VERSION_11_1] {
                        let mut fns: Box<NV_ENCODE_API_FUNCTION_LIST> =
                            Box::new(unsafe { std::mem::zeroed() });
                        fns.version = nvenc_struct_version(2, candidate);
                        let st = unsafe { create_inst(&mut *fns) };
                        if st == NV_ENC_SUCCESS {
                            return Ok(Self {
                                _lib: lib,
                                api_version: candidate,
                                max_driver_version: max_ver,
                                fns,
                            });
                        }
                    }
                    return Err(format!(
                        "NvEncodeAPICreateInstance failed for ABI 12.0 and 11.1 (driver max={max_ver})"
                    ));
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(last_err)
    }
}
