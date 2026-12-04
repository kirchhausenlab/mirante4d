use m4d_video_enc::{
    EncoderBackendKind, EncoderConfig, EncoderError, LosslessEncoder, VideoCodec, VideoEncoder,
    create_encoder_or_lossless, create_hardware_encoder,
};

fn has_annex_b_start_code(data: &[u8]) -> bool {
    data.windows(4).any(|w| w == [0, 0, 0, 1]) || data.windows(3).any(|w| w == [0, 0, 1])
}

#[test]
fn lossless_zstd_roundtrip_and_config_validation() {
    let bad_align = EncoderConfig {
        width: 250,
        height: 128,
        fps: 72,
        bitrate_bps: 20_000_000,
        codec: VideoCodec::H264,
        zstd_level: 1,
    };
    assert!(matches!(
        bad_align.validate(),
        Err(EncoderError::InvalidConfig(_))
    ));
    let zero_fps = EncoderConfig {
        width: 256,
        height: 128,
        fps: 0,
        bitrate_bps: 20_000_000,
        codec: VideoCodec::LosslessZstd,
        zstd_level: 1,
    };
    assert!(matches!(
        zero_fps.validate(),
        Err(EncoderError::InvalidConfig(_))
    ));

    let cfg = EncoderConfig {
        width: 256,
        height: 128,
        fps: 72,
        bitrate_bps: 20_000_000,
        codec: VideoCodec::LosslessZstd,
        zstd_level: 1,
    };
    let mut enc = LosslessEncoder::new(cfg).unwrap();
    assert_eq!(enc.backend(), EncoderBackendKind::LosslessZstd);
    assert_eq!(enc.codec(), VideoCodec::LosslessZstd);

    let mut rgba = vec![0u8; 256 * 128 * 4];
    for (i, chunk) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        chunk[0] = (i % 251) as u8;
        chunk[1] = ((i * 7) % 251) as u8;
        chunk[2] = ((i * 13) % 251) as u8;
        chunk[3] = 255;
    }
    let comp = enc.encode_rgba8(&rgba, 256, 128).unwrap();
    assert!(comp.len() < rgba.len());
    assert_eq!(LosslessEncoder::decompress_bytes(&comp).unwrap(), rgba);

    let alpha: Vec<u8> = (0..256 * 128)
        .map(|i| if i % 3 == 0 { 255 } else { 0 })
        .collect();
    let comp_a = enc.encode_r8(&alpha, 256, 128).unwrap();
    assert_eq!(LosslessEncoder::decompress_bytes(&comp_a).unwrap(), alpha);

    let nv12 = vec![128u8; 256 * 128 * 3 / 2];
    let pkt = enc.encode_nv12(&nv12, true).unwrap();
    assert!(pkt.is_keyframe);
    assert_eq!(LosslessEncoder::decompress_bytes(&pkt.data).unwrap(), nv12);

    let mut fb = create_encoder_or_lossless(cfg).unwrap();
    assert_eq!(fb.backend(), EncoderBackendKind::LosslessZstd);
    let fb_pkt = fb.encode_nv12(&nv12, true).unwrap();
    assert_eq!(
        LosslessEncoder::decompress_bytes(&fb_pkt.data).unwrap(),
        nv12
    );
}

#[test]
fn single_pass_hardware_encoder_bitstream_or_clean_unsupported_error() {
    let cfg = EncoderConfig {
        width: 256,
        height: 128,
        fps: 72,
        bitrate_bps: 20_000_000,
        codec: VideoCodec::H264,
        zstd_level: 1,
    };
    let nv12 = vec![96u8; 256 * 128 * 3 / 2];
    match create_hardware_encoder(cfg) {
        Ok(mut enc) => {
            assert_ne!(enc.backend(), EncoderBackendKind::LosslessZstd);
            let idr = enc.encode_nv12(&nv12, true).unwrap();
            assert!(!idr.data.is_empty() && idr.is_keyframe && has_annex_b_start_code(&idr.data));
            let p_frame = enc.encode_nv12(&nv12, false).unwrap();
            assert!(!p_frame.data.is_empty() && !p_frame.is_keyframe);
            enc.reconfigure(EncoderConfig {
                width: 512,
                height: 256,
                ..cfg
            })
            .unwrap();
            let nv12_big = vec![96u8; 512 * 256 * 3 / 2];
            let idr2 = enc.encode_nv12(&nv12_big, true).unwrap();
            assert!(
                !idr2.data.is_empty() && idr2.is_keyframe && has_annex_b_start_code(&idr2.data)
            );
        }
        Err(err) => {
            assert!(
                matches!(
                    err,
                    EncoderError::UnsupportedDevice(_) | EncoderError::LibraryNotFound(_)
                ),
                "unexpected hardware encoder failure variant: {err}"
            );
            #[cfg(target_os = "linux")]
            {
                let va = m4d_video_enc::VaApiEncoder::new(cfg);
                assert!(matches!(
                    va,
                    Err(EncoderError::UnsupportedDevice(_) | EncoderError::LibraryNotFound(_))
                ));
            }
        }
    }
}
