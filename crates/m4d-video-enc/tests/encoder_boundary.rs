use m4d_video_enc::{
    EncoderBackendKind, EncoderConfig, EncoderError, LosslessEncoder, VideoCodec, VideoEncoder,
    annex_b_contains_idr, create_encoder_or_lossless, create_hardware_encoder,
};

fn has_annex_b_start_code(data: &[u8]) -> bool {
    data.windows(4).any(|w| w == [0, 0, 0, 1]) || data.windows(3).any(|w| w == [0, 0, 1])
}

fn annex_b_nal_types(data: &[u8], codec: VideoCodec) -> Vec<u8> {
    let mut out = Vec::new();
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
            let ntype = match codec {
                VideoCodec::H264 => nal_byte & 0x1F,
                VideoCodec::Hevc => (nal_byte >> 1) & 0x3F,
                VideoCodec::LosslessZstd => nal_byte,
            };
            out.push(ntype);
        }
        i = nal_pos;
    }
    out
}

#[test]
fn annex_b_idr_detection_for_h264_and_hevc() {
    let h264_idr_4b = [
        0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x68, 0xCE, 0, 0, 0, 1, 0x65, 0x88,
    ];
    let h264_idr_3b = [0, 0, 1, 0x65, 0x88];
    let h264_p = [0, 0, 0, 1, 0x41, 0x9A, 0x24];
    assert!(annex_b_contains_idr(&h264_idr_4b, VideoCodec::H264));
    assert!(annex_b_contains_idr(&h264_idr_3b, VideoCodec::H264));
    assert!(!annex_b_contains_idr(&h264_p, VideoCodec::H264));
    assert!(!annex_b_contains_idr(&[], VideoCodec::H264));
    assert!(!annex_b_contains_idr(&[0, 0, 0, 1], VideoCodec::H264));

    let hevc_idr_radl = [0, 0, 0, 1, 19 << 1, 0x01, 0xAF];
    let hevc_idr_nlp = [0, 0, 1, 20 << 1, 0x01, 0xAF];
    let hevc_trail = [0, 0, 0, 1, 1 << 1, 0x01, 0xAF];
    assert!(annex_b_contains_idr(&hevc_idr_radl, VideoCodec::Hevc));
    assert!(annex_b_contains_idr(&hevc_idr_nlp, VideoCodec::Hevc));
    assert!(!annex_b_contains_idr(&hevc_trail, VideoCodec::Hevc));
    assert!(!annex_b_contains_idr(
        &h264_idr_4b,
        VideoCodec::LosslessZstd
    ));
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
    let oversized = EncoderConfig {
        width: 32768,
        height: 32768,
        fps: 60,
        bitrate_bps: 20_000_000,
        codec: VideoCodec::H264,
        zstd_level: 1,
    };
    assert!(matches!(
        oversized.validate(),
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
fn hardware_encoder_gop_idr_persistence_reconfigure_or_clean_unsupported_error() {
    let cfg = EncoderConfig {
        width: 256,
        height: 128,
        fps: 72,
        bitrate_bps: 20_000_000,
        codec: VideoCodec::H264,
        zstd_level: 1,
    };
    let bad_cfg = EncoderConfig {
        width: 250,
        height: 128,
        ..cfg
    };
    assert!(matches!(
        create_hardware_encoder(bad_cfg),
        Err(EncoderError::InvalidConfig(_))
    ));
    #[cfg(target_os = "linux")]
    {
        assert!(matches!(
            m4d_video_enc::VaApiEncoder::new(bad_cfg),
            Err(EncoderError::InvalidConfig(_))
        ));
        assert!(matches!(
            m4d_video_enc::NvencEncoder::new(bad_cfg),
            Err(EncoderError::InvalidConfig(_))
        ));
        assert!(matches!(
            m4d_video_enc::NvencEncoder::new(EncoderConfig {
                codec: VideoCodec::LosslessZstd,
                ..cfg
            }),
            Err(EncoderError::InvalidConfig(_))
        ));
    }

    let nv12 = vec![96u8; 256 * 128 * 3 / 2];
    match create_hardware_encoder(cfg) {
        Ok(mut enc) => {
            assert_ne!(enc.backend(), EncoderBackendKind::LosslessZstd);
            let idr = enc.encode_nv12(&nv12, true).unwrap();
            assert!(
                !idr.data.is_empty()
                    && idr.is_keyframe
                    && has_annex_b_start_code(&idr.data)
                    && annex_b_contains_idr(&idr.data, cfg.codec)
            );
            for frame in 1..24 {
                let p_frame = enc.encode_nv12(&nv12, false).unwrap();
                assert!(
                    !p_frame.data.is_empty() && !p_frame.is_keyframe,
                    "frame {frame} should be non-empty P-frame"
                );
            }
            enc.force_idr();
            assert!(enc.encode_nv12(&[0u8; 16], false).is_err());
            let recovered_idr = enc.encode_nv12(&nv12, false).unwrap();
            assert!(
                recovered_idr.is_keyframe && annex_b_contains_idr(&recovered_idr.data, cfg.codec),
                "expected IDR after force_idr+error: backend={:?} is_keyframe={} len={} nal_types={:?}",
                recovered_idr.backend,
                recovered_idr.is_keyframe,
                recovered_idr.data.len(),
                annex_b_nal_types(&recovered_idr.data, cfg.codec)
            );

            assert!(enc.reconfigure(bad_cfg).is_err());
            let still_ok = enc.encode_nv12(&nv12, false).unwrap();
            assert!(!still_ok.data.is_empty());

            enc.reconfigure(EncoderConfig {
                width: 512,
                height: 256,
                ..cfg
            })
            .unwrap();
            let nv12_big = vec![96u8; 512 * 256 * 3 / 2];
            let idr2 = enc.encode_nv12(&nv12_big, false).unwrap();
            assert!(
                !idr2.data.is_empty()
                    && idr2.is_keyframe
                    && has_annex_b_start_code(&idr2.data)
                    && annex_b_contains_idr(&idr2.data, cfg.codec)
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
        }
    }

    #[cfg(target_os = "linux")]
    match m4d_video_enc::VaApiEncoder::new(cfg) {
        Ok(mut va) => {
            let idr = va.encode_nv12(&nv12, true).unwrap();
            assert!(idr.is_keyframe && annex_b_contains_idr(&idr.data, cfg.codec));
            for frame in 1..24 {
                let p = va.encode_nv12(&nv12, false).unwrap();
                assert!(!p.data.is_empty() && !p.is_keyframe, "VA frame {frame}");
            }
            assert!(va.encode_nv12(&[0u8; 16], true).is_err());
            let forced_after_err = va.encode_nv12(&nv12, false).unwrap();
            assert!(
                forced_after_err.is_keyframe
                    && annex_b_contains_idr(&forced_after_err.data, cfg.codec)
            );
        }
        Err(err) => {
            assert!(matches!(
                err,
                EncoderError::UnsupportedDevice(_) | EncoderError::LibraryNotFound(_)
            ));
        }
    }
}
