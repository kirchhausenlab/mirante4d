pub mod lossless;
#[cfg(target_os = "windows")]
pub mod mediafoundation;
#[cfg(target_os = "windows")]
mod mediafoundation_ffi;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod nvenc;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod nvenc_ffi;
#[cfg(target_os = "linux")]
pub mod vaapi;
#[cfg(target_os = "linux")]
mod vaapi_ffi;
#[cfg(target_os = "linux")]
mod vaapi_h264;
#[cfg(target_os = "macos")]
pub mod videotoolbox;
#[cfg(target_os = "macos")]
mod videotoolbox_ffi;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use lossless::LosslessEncoder;
#[cfg(target_os = "windows")]
pub use mediafoundation::MediaFoundationEncoder;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use nvenc::NvencEncoder;
#[cfg(target_os = "linux")]
pub use vaapi::VaApiEncoder;
#[cfg(target_os = "macos")]
pub use videotoolbox::VideoToolboxEncoder;

pub const VUI_VIDEO_FULL_RANGE_FLAG: u8 = 1;
pub const VUI_COLOUR_PRIMARIES_BT709: u8 = 1;
pub const VUI_TRANSFER_BT709: u8 = 1;
pub const VUI_MATRIX_BT709: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VideoCodec {
    H264,
    Hevc,
    LosslessZstd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EncoderBackendKind {
    Nvenc,
    VaApi,
    VideoToolbox,
    MediaFoundation,
    LosslessZstd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    pub codec: VideoCodec,
    pub zstd_level: i32,
}

impl Default for EncoderConfig {
    fn default() -> Self {
        Self {
            width: 2048,
            height: 1024,
            fps: 72,
            bitrate_bps: 35_000_000,
            codec: VideoCodec::H264,
            zstd_level: 1,
        }
    }
}

impl EncoderConfig {
    pub fn validate(&self) -> Result<(), EncoderError> {
        if self.width == 0 || self.height == 0 {
            return Err(EncoderError::InvalidConfig(
                "encoder dimensions must be non-zero".to_string(),
            ));
        }
        if self.width > 16384 || self.height > 16384 {
            return Err(EncoderError::InvalidConfig(format!(
                "encoder dimensions {}x{} exceed maximum 16384x16384",
                self.width, self.height
            )));
        }
        if self.codec != VideoCodec::LosslessZstd
            && (!self.width.is_multiple_of(16) || !self.height.is_multiple_of(16))
        {
            return Err(EncoderError::InvalidConfig(format!(
                "video encoder dimensions {}x{} must be divisible by 16",
                self.width, self.height
            )));
        }
        if self.fps == 0 {
            return Err(EncoderError::InvalidConfig(
                "encoder fps must be non-zero".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {
    pub data: Vec<u8>,
    pub is_keyframe: bool,
    pub codec: VideoCodec,
    pub backend: EncoderBackendKind,
}

#[derive(Debug, Error)]
pub enum EncoderError {
    #[error("encoder unsupported on current device: {0}")]
    UnsupportedDevice(String),
    #[error("encoder library unavailable: {0}")]
    LibraryNotFound(String),
    #[error("invalid encoder configuration: {0}")]
    InvalidConfig(String),
    #[error("encode failed: {0}")]
    EncodeFailed(String),
}

pub trait VideoEncoder: Send {
    fn backend(&self) -> EncoderBackendKind;
    fn codec(&self) -> VideoCodec;
    fn encode_nv12(&mut self, nv12: &[u8], force_idr: bool) -> Result<EncodedPacket, EncoderError>;
    fn reconfigure(&mut self, config: EncoderConfig) -> Result<(), EncoderError>;
    fn force_idr(&mut self);
}

pub fn discover_backends() -> Vec<EncoderBackendKind> {
    let mut out = Vec::new();
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    if nvenc::probe_nvenc_available() {
        out.push(EncoderBackendKind::Nvenc);
    }
    #[cfg(target_os = "linux")]
    if vaapi::probe_vaapi_available() {
        out.push(EncoderBackendKind::VaApi);
    }
    #[cfg(target_os = "macos")]
    if videotoolbox::probe_videotoolbox_available() {
        out.push(EncoderBackendKind::VideoToolbox);
    }
    #[cfg(target_os = "windows")]
    if mediafoundation::probe_mediafoundation_available() {
        out.push(EncoderBackendKind::MediaFoundation);
    }
    out.push(EncoderBackendKind::LosslessZstd);
    out
}

pub fn create_hardware_encoder(
    config: EncoderConfig,
) -> Result<Box<dyn VideoEncoder>, EncoderError> {
    config.validate()?;
    if config.codec == VideoCodec::LosslessZstd {
        return Ok(Box::new(LosslessEncoder::new(config)?));
    }
    #[cfg(target_os = "linux")]
    {
        match NvencEncoder::new(config) {
            Ok(enc) => Ok(Box::new(enc)),
            Err(nvenc_err) => match VaApiEncoder::new(config) {
                Ok(enc) => Ok(Box::new(enc)),
                Err(va_err) => Err(EncoderError::UnsupportedDevice(format!(
                    "NVENC unavailable ({nvenc_err}); VA-API unavailable ({va_err})"
                ))),
            },
        }
    }
    #[cfg(target_os = "macos")]
    {
        VideoToolboxEncoder::new(config).map(|e| Box::new(e) as Box<dyn VideoEncoder>)
    }
    #[cfg(target_os = "windows")]
    {
        match NvencEncoder::new(config) {
            Ok(enc) => Ok(Box::new(enc)),
            Err(nvenc_err) => match MediaFoundationEncoder::new(config) {
                Ok(enc) => Ok(Box::new(enc)),
                Err(mf_err) => Err(EncoderError::UnsupportedDevice(format!(
                    "NVENC unavailable ({nvenc_err}); MediaFoundation unavailable ({mf_err})"
                ))),
            },
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Err(EncoderError::UnsupportedDevice(
            "no hardware video encoder available on this platform".to_string(),
        ))
    }
}

pub fn create_encoder_or_lossless(
    config: EncoderConfig,
) -> Result<Box<dyn VideoEncoder>, EncoderError> {
    config.validate()?;
    if config.codec != VideoCodec::LosslessZstd
        && let Ok(hw) = create_hardware_encoder(config)
    {
        return Ok(hw);
    }
    Ok(Box::new(LosslessEncoder::new(EncoderConfig {
        codec: VideoCodec::LosslessZstd,
        ..config
    })?))
}

pub fn annex_b_contains_idr(data: &[u8], codec: VideoCodec) -> bool {
    let mut i = 0usize;
    let len = data.len();
    while i + 3 < len {
        let sc_len = if i + 4 <= len && data[i..i + 4] == [0, 0, 0, 1] {
            4
        } else if data[i..i + 3] == [0, 0, 1] {
            3
        } else {
            i += 1;
            continue;
        };
        let nal_pos = i + sc_len;
        if nal_pos < len {
            let nal_byte = data[nal_pos];
            let is_idr = match codec {
                VideoCodec::H264 => (nal_byte & 0x1F) == 5,
                VideoCodec::Hevc => {
                    let ntype = (nal_byte >> 1) & 0x3F;
                    ntype == 19 || ntype == 20
                }
                VideoCodec::LosslessZstd => false,
            };
            if is_idr {
                return true;
            }
        }
        i = nal_pos;
    }
    false
}
