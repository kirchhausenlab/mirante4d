use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VideoCodec, VideoEncoder,
};

pub struct LosslessEncoder {
    config: EncoderConfig,
    threads: u32,
}

impl LosslessEncoder {
    pub fn new(config: EncoderConfig) -> Result<Self, EncoderError> {
        config.validate()?;
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 8) as u32)
            .unwrap_or(2);
        Ok(Self { config, threads })
    }

    pub fn encode_rgba8(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, EncoderError> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if rgba.len() != expected {
            return Err(EncoderError::InvalidConfig(format!(
                "rgba8 length {} does not match {}x{}x4 ({expected})",
                rgba.len(),
                width,
                height
            )));
        }
        compress_zstd_mt(rgba, self.config.zstd_level, self.threads)
    }

    pub fn encode_r8(&self, r8: &[u8], width: u32, height: u32) -> Result<Vec<u8>, EncoderError> {
        let expected = (width as usize).saturating_mul(height as usize);
        if r8.len() != expected {
            return Err(EncoderError::InvalidConfig(format!(
                "r8 length {} does not match {}x{} ({expected})",
                r8.len(),
                width,
                height
            )));
        }
        compress_zstd_mt(r8, self.config.zstd_level, self.threads)
    }

    pub fn compress_bytes(&self, raw: &[u8]) -> Result<Vec<u8>, EncoderError> {
        compress_zstd_mt(raw, self.config.zstd_level, self.threads)
    }

    pub fn decompress_bytes(compressed: &[u8]) -> Result<Vec<u8>, EncoderError> {
        zstd::stream::decode_all(compressed)
            .map_err(|e| EncoderError::EncodeFailed(format!("zstd decode failed: {e}")))
    }
}

impl VideoEncoder for LosslessEncoder {
    fn backend(&self) -> EncoderBackendKind {
        EncoderBackendKind::LosslessZstd
    }

    fn codec(&self) -> VideoCodec {
        VideoCodec::LosslessZstd
    }

    fn encode_nv12(
        &mut self,
        nv12: &[u8],
        _force_idr: bool,
    ) -> Result<EncodedPacket, EncoderError> {
        let expected =
            (self.config.width as usize).saturating_mul(self.config.height as usize) * 3 / 2;
        if nv12.len() != expected {
            return Err(EncoderError::InvalidConfig(format!(
                "nv12 length {} does not match expected {expected}",
                nv12.len()
            )));
        }
        let data = compress_zstd_mt(nv12, self.config.zstd_level, self.threads)?;
        Ok(EncodedPacket {
            data,
            is_keyframe: true,
            codec: VideoCodec::LosslessZstd,
            backend: EncoderBackendKind::LosslessZstd,
        })
    }

    fn reconfigure(&mut self, config: EncoderConfig) -> Result<(), EncoderError> {
        config.validate()?;
        self.config = config;
        Ok(())
    }

    fn force_idr(&mut self) {}
}

pub fn compress_zstd_mt(data: &[u8], level: i32, threads: u32) -> Result<Vec<u8>, EncoderError> {
    let mut enc = zstd::stream::Encoder::new(Vec::with_capacity(data.len() / 2), level)
        .map_err(|e| EncoderError::EncodeFailed(format!("zstd init failed: {e}")))?;
    if threads > 1 && data.len() >= 128 * 1024 {
        let _ = enc.multithread(threads);
    }
    let _ = enc.set_pledged_src_size(Some(data.len() as u64));
    std::io::Write::write_all(&mut enc, data)
        .map_err(|e| EncoderError::EncodeFailed(format!("zstd write failed: {e}")))?;
    enc.finish()
        .map_err(|e| EncoderError::EncodeFailed(format!("zstd finish failed: {e}")))
}
