#![allow(unsafe_code)]

use crate::nvenc_ffi::{
    CUDA_SUCCESS, CUcontext, CUdevice, CudaApi, NV_ENC_BUFFER_FORMAT_NV12, NV_ENC_CODEC_H264_GUID,
    NV_ENC_CODEC_HEVC_GUID, NV_ENC_CONFIG, NV_ENC_CREATE_BITSTREAM_BUFFER,
    NV_ENC_CREATE_INPUT_BUFFER, NV_ENC_DEVICE_TYPE_CUDA, NV_ENC_ERR_NO_ENCODE_DEVICE,
    NV_ENC_ERR_UNSUPPORTED_DEVICE, NV_ENC_H264_PROFILE_HIGH_GUID, NV_ENC_HEVC_PROFILE_MAIN_GUID,
    NV_ENC_INFINITE_GOPLENGTH, NV_ENC_INITIALIZE_PARAMS, NV_ENC_LOCK_BITSTREAM,
    NV_ENC_LOCK_INPUT_BUFFER, NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS, NV_ENC_PARAMS_RC_CBR,
    NV_ENC_PIC_FLAG_FORCEIDR, NV_ENC_PIC_FLAG_OUTPUT_SPSPPS, NV_ENC_PIC_PARAMS,
    NV_ENC_PIC_STRUCT_FRAME, NV_ENC_PIC_TYPE_IDR, NV_ENC_PIC_TYPE_P, NV_ENC_PRESET_CONFIG,
    NV_ENC_PRESET_P3_GUID, NV_ENC_RECONFIGURE_PARAMS, NV_ENC_SUCCESS,
    NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY, NvencApi, nvenc_config_ver, nvenc_lock_bitstream_ver,
    nvenc_struct_version, nvenc_struct_version_ex,
};
use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VUI_COLOUR_PRIMARIES_BT709,
    VUI_MATRIX_BT709, VUI_TRANSFER_BT709, VUI_VIDEO_FULL_RANGE_FLAG, VideoCodec, VideoEncoder,
};
use std::ffi::c_void;

pub struct NvencEncoder {
    cuda: CudaApi,
    nvenc: NvencApi,
    device: CUdevice,
    ctx: CUcontext,
    session: *mut c_void,
    input_buf: *mut c_void,
    bitstream_buf: *mut c_void,
    config: EncoderConfig,
    max_width: u32,
    max_height: u32,
    encode_cfg: Box<NV_ENC_CONFIG>,
    frame_idx: u32,
    pending_idr: bool,
}

unsafe impl Send for NvencEncoder {}

pub fn probe_nvenc_available() -> bool {
    let Ok(cuda) = CudaApi::load() else {
        return false;
    };
    let Ok(nvenc) = NvencApi::load() else {
        return false;
    };
    open_first_capable_session(&cuda, &nvenc)
        .map(|(dev, _ctx, session)| {
            if let Some(destroy) = nvenc.fns.nvEncDestroyEncoder {
                unsafe {
                    let _ = destroy(session);
                }
            }
            unsafe {
                let _ = (cuda.cu_primary_ctx_release)(dev);
            }
            true
        })
        .unwrap_or(false)
}

fn open_first_capable_session(
    cuda: &CudaApi,
    nvenc: &NvencApi,
) -> Result<(CUdevice, CUcontext, *mut c_void), EncoderError> {
    let st = unsafe { (cuda.cu_init)(0) };
    if st != CUDA_SUCCESS {
        return Err(EncoderError::UnsupportedDevice(format!(
            "cuInit failed with code {st}"
        )));
    }
    let mut count = 0i32;
    let st = unsafe { (cuda.cu_device_get_count)(&mut count) };
    if st != CUDA_SUCCESS || count <= 0 {
        return Err(EncoderError::UnsupportedDevice(
            "no CUDA devices found".to_string(),
        ));
    }
    let open_ex = nvenc
        .fns
        .nvEncOpenEncodeSessionEx
        .ok_or_else(|| EncoderError::LibraryNotFound("missing nvEncOpenEncodeSessionEx".into()))?;

    let mut last_err = EncoderError::UnsupportedDevice("no NVENC-capable CUDA device".into());
    for ordinal in 0..count {
        let mut dev: CUdevice = 0;
        if unsafe { (cuda.cu_device_get)(&mut dev, ordinal) } != CUDA_SUCCESS {
            continue;
        }
        let mut ctx: CUcontext = std::ptr::null_mut();
        if unsafe { (cuda.cu_primary_ctx_retain)(&mut ctx, dev) } != CUDA_SUCCESS {
            continue;
        }
        if unsafe { (cuda.cu_ctx_set_current)(ctx) } != CUDA_SUCCESS {
            unsafe {
                let _ = (cuda.cu_primary_ctx_release)(dev);
            }
            continue;
        }
        let mut params: NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS = unsafe { std::mem::zeroed() };
        params.version = nvenc_struct_version(1, nvenc.api_version);
        params.deviceType = NV_ENC_DEVICE_TYPE_CUDA;
        params.device = ctx;
        params.apiVersion = nvenc.api_version;
        let mut session: *mut c_void = std::ptr::null_mut();
        let res = unsafe { open_ex(&mut params, &mut session) };
        if res == NV_ENC_SUCCESS && !session.is_null() {
            return Ok((dev, ctx, session));
        }
        unsafe {
            let _ = (cuda.cu_primary_ctx_release)(dev);
        }
        last_err = if res == NV_ENC_ERR_UNSUPPORTED_DEVICE || res == NV_ENC_ERR_NO_ENCODE_DEVICE {
            EncoderError::UnsupportedDevice(format!(
                "CUDA device {ordinal} does not support NVENC (status {res})"
            ))
        } else {
            EncoderError::EncodeFailed(format!("nvEncOpenEncodeSessionEx failed with status {res}"))
        };
    }
    Err(last_err)
}

impl NvencEncoder {
    pub fn new(config: EncoderConfig) -> Result<Self, EncoderError> {
        config.validate()?;
        if config.codec == VideoCodec::LosslessZstd {
            return Err(EncoderError::InvalidConfig(
                "NVENC requires H264 or Hevc codec".to_string(),
            ));
        }
        let cuda = CudaApi::load().map_err(EncoderError::LibraryNotFound)?;
        let nvenc = NvencApi::load().map_err(EncoderError::LibraryNotFound)?;
        let (device, ctx, session) = open_first_capable_session(&cuda, &nvenc)?;

        let mut encoder = Self {
            cuda,
            nvenc,
            device,
            ctx,
            session,
            input_buf: std::ptr::null_mut(),
            bitstream_buf: std::ptr::null_mut(),
            config,
            max_width: config.width.max(3072),
            max_height: config.height.max(1536),
            encode_cfg: Box::new(unsafe { std::mem::zeroed() }),
            frame_idx: 0,
            pending_idr: true,
        };
        encoder.init_session(config)?;
        Ok(encoder)
    }

    fn build_init_params(
        &mut self,
        config: EncoderConfig,
    ) -> Result<NV_ENC_INITIALIZE_PARAMS, EncoderError> {
        let codec_guid = match config.codec {
            VideoCodec::H264 => NV_ENC_CODEC_H264_GUID,
            VideoCodec::Hevc => NV_ENC_CODEC_HEVC_GUID,
            VideoCodec::LosslessZstd => {
                return Err(EncoderError::InvalidConfig(
                    "invalid codec for NVENC".into(),
                ));
            }
        };
        let profile_guid = match config.codec {
            VideoCodec::H264 => NV_ENC_H264_PROFILE_HIGH_GUID,
            VideoCodec::Hevc => NV_ENC_HEVC_PROFILE_MAIN_GUID,
            VideoCodec::LosslessZstd => unreachable!(),
        };

        let get_preset_ex = self.nvenc.fns.nvEncGetEncodePresetConfigEx.ok_or_else(|| {
            EncoderError::LibraryNotFound("missing nvEncGetEncodePresetConfigEx".into())
        })?;
        let mut preset: NV_ENC_PRESET_CONFIG = unsafe { std::mem::zeroed() };
        preset.version = nvenc_struct_version_ex(4, self.nvenc.api_version);
        preset.presetCfg.version = nvenc_config_ver(self.nvenc.api_version);
        let st = unsafe {
            get_preset_ex(
                self.session,
                codec_guid,
                NV_ENC_PRESET_P3_GUID,
                NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
                &mut preset,
            )
        };
        if st != NV_ENC_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncGetEncodePresetConfigEx failed: {st}"
            )));
        }

        let mut cfg = preset.presetCfg;
        cfg.version = nvenc_config_ver(self.nvenc.api_version);
        cfg.profileGuid = profile_guid;
        cfg.gopLength = NV_ENC_INFINITE_GOPLENGTH;
        cfg.frameIntervalP = 1;
        cfg.rcParams.rateControlMode = NV_ENC_PARAMS_RC_CBR;
        cfg.rcParams.averageBitRate = config.bitrate_bps;
        cfg.rcParams.maxBitRate = config.bitrate_bps;
        cfg.rcParams.vbvBufferSize = (config.bitrate_bps / config.fps.max(1)).max(65536);
        cfg.rcParams.vbvInitialDelay = cfg.rcParams.vbvBufferSize;
        cfg.rcParams.bitfields |= 1 << 9;

        match config.codec {
            VideoCodec::H264 => unsafe {
                cfg.encodeCodecConfig.h264Config.bitfields |= 1 << 12;
                cfg.encodeCodecConfig.h264Config.idrPeriod = NV_ENC_INFINITE_GOPLENGTH;
                let vui = &mut cfg.encodeCodecConfig.h264Config.h264VUIParameters;
                vui.videoSignalTypePresentFlag = 1;
                vui.videoFormat = 5;
                vui.videoFullRangeFlag = u32::from(VUI_VIDEO_FULL_RANGE_FLAG);
                vui.colourDescriptionPresentFlag = 1;
                vui.colourPrimaries = u32::from(VUI_COLOUR_PRIMARIES_BT709);
                vui.transferCharacteristics = u32::from(VUI_TRANSFER_BT709);
                vui.colourMatrix = u32::from(VUI_MATRIX_BT709);
            },
            VideoCodec::Hevc => unsafe {
                cfg.encodeCodecConfig.hevcConfig.bitfields |= 1 << 7;
                cfg.encodeCodecConfig.hevcConfig.idrPeriod = NV_ENC_INFINITE_GOPLENGTH;
                let vui = &mut cfg.encodeCodecConfig.hevcConfig.hevcVUIParameters;
                vui.videoSignalTypePresentFlag = 1;
                vui.videoFormat = 5;
                vui.videoFullRangeFlag = u32::from(VUI_VIDEO_FULL_RANGE_FLAG);
                vui.colourDescriptionPresentFlag = 1;
                vui.colourPrimaries = u32::from(VUI_COLOUR_PRIMARIES_BT709);
                vui.transferCharacteristics = u32::from(VUI_TRANSFER_BT709);
                vui.colourMatrix = u32::from(VUI_MATRIX_BT709);
            },
            VideoCodec::LosslessZstd => unreachable!(),
        }

        *self.encode_cfg = cfg;

        let mut init: NV_ENC_INITIALIZE_PARAMS = unsafe { std::mem::zeroed() };
        init.version = nvenc_struct_version_ex(5, self.nvenc.api_version);
        init.encodeGuid = codec_guid;
        init.presetGuid = NV_ENC_PRESET_P3_GUID;
        init.encodeWidth = config.width;
        init.encodeHeight = config.height;
        init.darWidth = config.width;
        init.darHeight = config.height;
        init.frameRateNum = config.fps;
        init.frameRateDen = 1;
        init.enableEncodeAsync = 0;
        init.enablePTD = 1;
        init.encodeConfig = &mut *self.encode_cfg;
        init.maxEncodeWidth = self.max_width;
        init.maxEncodeHeight = self.max_height;
        init.tuningInfo = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
        init.bufferFormat = NV_ENC_BUFFER_FORMAT_NV12;
        Ok(init)
    }

    fn init_session(&mut self, config: EncoderConfig) -> Result<(), EncoderError> {
        let _ = unsafe { (self.cuda.cu_ctx_set_current)(self.ctx) };
        let mut init = self.build_init_params(config)?;
        let init_fn = self.nvenc.fns.nvEncInitializeEncoder.ok_or_else(|| {
            EncoderError::LibraryNotFound("missing nvEncInitializeEncoder".into())
        })?;
        let st = unsafe { init_fn(self.session, &mut init) };
        if st != NV_ENC_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncInitializeEncoder failed: {st}"
            )));
        }
        self.allocate_buffers(config)?;
        self.config = config;
        self.pending_idr = true;
        Ok(())
    }

    fn allocate_buffers(&mut self, config: EncoderConfig) -> Result<(), EncoderError> {
        self.destroy_buffers();
        let create_in = self.nvenc.fns.nvEncCreateInputBuffer.ok_or_else(|| {
            EncoderError::LibraryNotFound("missing nvEncCreateInputBuffer".into())
        })?;
        let mut in_p: NV_ENC_CREATE_INPUT_BUFFER = unsafe { std::mem::zeroed() };
        in_p.version = nvenc_struct_version(1, self.nvenc.api_version);
        in_p.width = config.width;
        in_p.height = config.height;
        in_p.bufferFmt = NV_ENC_BUFFER_FORMAT_NV12;
        let st = unsafe { create_in(self.session, &mut in_p) };
        if st != NV_ENC_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncCreateInputBuffer failed: {st}"
            )));
        }
        self.input_buf = in_p.inputBuffer;

        let create_bs = self.nvenc.fns.nvEncCreateBitstreamBuffer.ok_or_else(|| {
            EncoderError::LibraryNotFound("missing nvEncCreateBitstreamBuffer".into())
        })?;
        let mut bs_p: NV_ENC_CREATE_BITSTREAM_BUFFER = unsafe { std::mem::zeroed() };
        bs_p.version = nvenc_struct_version(1, self.nvenc.api_version);
        let st = unsafe { create_bs(self.session, &mut bs_p) };
        if st != NV_ENC_SUCCESS {
            self.destroy_buffers();
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncCreateBitstreamBuffer failed: {st}"
            )));
        }
        self.bitstream_buf = bs_p.bitstreamBuffer;
        Ok(())
    }

    fn destroy_buffers(&mut self) {
        if !self.input_buf.is_null() {
            if let Some(f) = self.nvenc.fns.nvEncDestroyInputBuffer {
                unsafe {
                    let _ = f(self.session, self.input_buf);
                }
            }
            self.input_buf = std::ptr::null_mut();
        }
        if !self.bitstream_buf.is_null() {
            if let Some(f) = self.nvenc.fns.nvEncDestroyBitstreamBuffer {
                unsafe {
                    let _ = f(self.session, self.bitstream_buf);
                }
            }
            self.bitstream_buf = std::ptr::null_mut();
        }
    }
}

impl VideoEncoder for NvencEncoder {
    fn backend(&self) -> EncoderBackendKind {
        EncoderBackendKind::Nvenc
    }

    fn codec(&self) -> VideoCodec {
        self.config.codec
    }

    fn encode_nv12(&mut self, nv12: &[u8], force_idr: bool) -> Result<EncodedPacket, EncoderError> {
        let w = self.config.width as usize;
        let h = self.config.height as usize;
        let expected = w * h * 3 / 2;
        if nv12.len() != expected {
            return Err(EncoderError::InvalidConfig(format!(
                "nv12 length {} != expected {expected}",
                nv12.len()
            )));
        }
        let _ = unsafe { (self.cuda.cu_ctx_set_current)(self.ctx) };

        let lock_in =
            self.nvenc.fns.nvEncLockInputBuffer.ok_or_else(|| {
                EncoderError::LibraryNotFound("missing nvEncLockInputBuffer".into())
            })?;
        let unlock_in = self.nvenc.fns.nvEncUnlockInputBuffer.ok_or_else(|| {
            EncoderError::LibraryNotFound("missing nvEncUnlockInputBuffer".into())
        })?;
        let mut lock_in_p: NV_ENC_LOCK_INPUT_BUFFER = unsafe { std::mem::zeroed() };
        lock_in_p.version = nvenc_struct_version(1, self.nvenc.api_version);
        lock_in_p.inputBuffer = self.input_buf;
        let st = unsafe { lock_in(self.session, &mut lock_in_p) };
        if st != NV_ENC_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncLockInputBuffer failed: {st}"
            )));
        }

        let pitch = lock_in_p.pitch as usize;
        let dst_ptr = lock_in_p.bufferDataPtr as *mut u8;
        let total_rows = h + h / 2;
        for row in 0..total_rows {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    nv12.as_ptr().add(row * w),
                    dst_ptr.add(row * pitch),
                    w,
                );
            }
        }
        let _ = unsafe { unlock_in(self.session, self.input_buf) };

        let is_idr = force_idr || self.pending_idr;
        self.pending_idr = false;

        let encode_fn =
            self.nvenc.fns.nvEncEncodePicture.ok_or_else(|| {
                EncoderError::LibraryNotFound("missing nvEncEncodePicture".into())
            })?;
        let mut pic: NV_ENC_PIC_PARAMS = unsafe { std::mem::zeroed() };
        pic.version = nvenc_struct_version_ex(4, self.nvenc.api_version);
        pic.inputWidth = self.config.width;
        pic.inputHeight = self.config.height;
        pic.inputPitch = lock_in_p.pitch;
        pic.encodePicFlags = if is_idr {
            NV_ENC_PIC_FLAG_FORCEIDR | NV_ENC_PIC_FLAG_OUTPUT_SPSPPS
        } else {
            0
        };
        pic.frameIdx = self.frame_idx;
        pic.inputTimeStamp = u64::from(self.frame_idx);
        pic.inputBuffer = self.input_buf;
        pic.outputBitstream = self.bitstream_buf;
        pic.bufferFmt = NV_ENC_BUFFER_FORMAT_NV12;
        pic.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
        pic.pictureType = if is_idr {
            NV_ENC_PIC_TYPE_IDR
        } else {
            NV_ENC_PIC_TYPE_P
        };
        let st = unsafe { encode_fn(self.session, &mut pic) };
        if st != NV_ENC_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncEncodePicture failed: {st}"
            )));
        }
        self.frame_idx = self.frame_idx.wrapping_add(1);

        let lock_bs =
            self.nvenc.fns.nvEncLockBitstream.ok_or_else(|| {
                EncoderError::LibraryNotFound("missing nvEncLockBitstream".into())
            })?;
        let unlock_bs =
            self.nvenc.fns.nvEncUnlockBitstream.ok_or_else(|| {
                EncoderError::LibraryNotFound("missing nvEncUnlockBitstream".into())
            })?;
        let mut lock_bs_p: NV_ENC_LOCK_BITSTREAM = unsafe { std::mem::zeroed() };
        lock_bs_p.version = nvenc_lock_bitstream_ver(self.nvenc.api_version);
        lock_bs_p.outputBitstream = self.bitstream_buf;
        let st = unsafe { lock_bs(self.session, &mut lock_bs_p) };
        if st != NV_ENC_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncLockBitstream failed: {st}"
            )));
        }

        let size = lock_bs_p.bitstreamSizeInBytes as usize;
        let data = unsafe {
            std::slice::from_raw_parts(lock_bs_p.bitstreamBufferPtr as *const u8, size).to_vec()
        };
        let keyframe = lock_bs_p.pictureType == NV_ENC_PIC_TYPE_IDR || is_idr;
        let _ = unsafe { unlock_bs(self.session, self.bitstream_buf) };

        Ok(EncodedPacket {
            data,
            is_keyframe: keyframe,
            codec: self.config.codec,
            backend: EncoderBackendKind::Nvenc,
        })
    }

    fn reconfigure(&mut self, config: EncoderConfig) -> Result<(), EncoderError> {
        config.validate()?;
        if config.codec != self.config.codec
            || config.width > self.max_width
            || config.height > self.max_height
        {
            *self = Self::new(config)?;
            return Ok(());
        }
        let _ = unsafe { (self.cuda.cu_ctx_set_current)(self.ctx) };
        let init = self.build_init_params(config)?;
        let reconf_fn = self.nvenc.fns.nvEncReconfigureEncoder.ok_or_else(|| {
            EncoderError::LibraryNotFound("missing nvEncReconfigureEncoder".into())
        })?;
        let mut rp = NV_ENC_RECONFIGURE_PARAMS {
            version: nvenc_struct_version_ex(1, self.nvenc.api_version),
            reInitEncodeParams: init,
            bitfields: 0x3,
        };
        let st = unsafe { reconf_fn(self.session, &mut rp) };
        if st != NV_ENC_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "nvEncReconfigureEncoder failed: {st}"
            )));
        }
        self.allocate_buffers(config)?;
        self.config = config;
        self.pending_idr = true;
        Ok(())
    }

    fn force_idr(&mut self) {
        self.pending_idr = true;
    }
}

impl Drop for NvencEncoder {
    fn drop(&mut self) {
        let _ = unsafe { (self.cuda.cu_ctx_set_current)(self.ctx) };
        self.destroy_buffers();
        if !self.session.is_null() {
            if let Some(f) = self.nvenc.fns.nvEncDestroyEncoder {
                unsafe {
                    let _ = f(self.session);
                }
            }
            self.session = std::ptr::null_mut();
        }
        unsafe {
            let _ = (self.cuda.cu_primary_ctx_release)(self.device);
        }
    }
}
