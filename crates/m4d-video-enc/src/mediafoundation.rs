#![allow(unsafe_code)]

use crate::mediafoundation_ffi::{
    CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE, CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE,
    CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT, CODECAPI_AV_ENC_MPV_GOP_SIZE,
    CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME, CODECAPI_AV_LOW_LATENCY_MODE, ComInitGuard, ComPtr,
    E_AV_ENC_COMMON_RATE_CONTROL_MODE_CBR, E_AV_ENC_H264_VPROFILE_BASE, FnAddBuf, FnGetOutAvail,
    FnGetOutInfo, FnLockBuf, FnProcIn, FnProcMsg, FnProcOut, FnSetI64, FnSetLen, FnSetType,
    FnToContig, FnUnlockBuf, HResult, IID_ICODEC_API, MF_E_NOTACCEPTING,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE,
    MF_MT_MPEG2_PROFILE, MF_VIDEO_FORMAT_H264, MF_VIDEO_FORMAT_HEVC, MF_VIDEO_FORMAT_NV12,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MfFns, MfSessionGuard,
    MftOutputDataBuffer, MftOutputStreamInfo, attr_set_u32, codec_api_set_bool, codec_api_set_u32,
    com_query_interface, com_release, set_common_video_attrs,
};
use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VideoCodec, VideoEncoder,
    annex_b_contains_idr,
};
use std::ffi::c_void;
use std::ptr;
use std::sync::mpsc;
use std::thread::JoinHandle;

enum MfCommand {
    Encode {
        nv12: Vec<u8>,
        force_idr: bool,
        reply: mpsc::SyncSender<(Vec<u8>, Result<EncodedPacket, EncoderError>)>,
    },
    ForceIdr,
    Shutdown,
}

struct MfInner<'a> {
    fns: &'a MfFns,
    codec_api: ComPtr,
    mft: ComPtr,
    provides_samples: bool,
    out_buf_size: u32,
    config: EncoderConfig,
    frame_index: i64,
    pending_idr: bool,
}

impl<'a> MfInner<'a> {
    fn new(fns: &'a MfFns, config: EncoderConfig) -> Result<Self, EncoderError> {
        let out_sub = match config.codec {
            VideoCodec::H264 => MF_VIDEO_FORMAT_H264,
            VideoCodec::Hevc => MF_VIDEO_FORMAT_HEVC,
            VideoCodec::LosslessZstd => {
                return Err(EncoderError::InvalidConfig(
                    "MediaFoundation does not encode LosslessZstd".to_string(),
                ));
            }
        };
        let activates = fns.enum_sync_activates(config.codec)?;
        let frame_size = (u64::from(config.width) << 32) | u64::from(config.height);
        let frame_rate = (u64::from(config.fps) << 32) | 1u64;

        unsafe {
            let mut selected = None;
            let mut last_hr = None;
            for act in &activates {
                let Some(candidate) = MfFns::activate_transform(act.as_ptr()) else {
                    continue;
                };
                let mut out_type = ComPtr::null();
                let mut in_type = ComPtr::null();
                if (fns.mf_create_media_type)(out_type.as_mut_ptr()) < 0
                    || out_type.is_null()
                    || (fns.mf_create_media_type)(in_type.as_mut_ptr()) < 0
                    || in_type.is_null()
                {
                    return Err(EncoderError::EncodeFailed(
                        "MFCreateMediaType failed".to_string(),
                    ));
                }
                let codec_api = ComPtr(com_query_interface(candidate.as_ptr(), &IID_ICODEC_API));
                if !codec_api.is_null() {
                    let _ = codec_api_set_u32(
                        codec_api.as_ptr(),
                        &CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE,
                        E_AV_ENC_COMMON_RATE_CONTROL_MODE_CBR,
                    );
                    let _ = codec_api_set_u32(
                        codec_api.as_ptr(),
                        &CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE,
                        config.bitrate_bps,
                    );
                    let _ = codec_api_set_u32(
                        codec_api.as_ptr(),
                        &CODECAPI_AV_ENC_MPV_GOP_SIZE,
                        config.fps.saturating_mul(10).max(60),
                    );
                    let _ = codec_api_set_u32(
                        codec_api.as_ptr(),
                        &CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT,
                        0,
                    );
                    if codec_api_set_bool(codec_api.as_ptr(), &CODECAPI_AV_LOW_LATENCY_MODE, true)
                        < 0
                    {
                        let _ =
                            codec_api_set_u32(codec_api.as_ptr(), &CODECAPI_AV_LOW_LATENCY_MODE, 1);
                    }
                }
                set_common_video_attrs(out_type.as_ptr(), &out_sub, frame_size, frame_rate);
                if config.codec == VideoCodec::H264 {
                    attr_set_u32(
                        out_type.as_ptr(),
                        &MF_MT_MPEG2_PROFILE,
                        E_AV_ENC_H264_VPROFILE_BASE,
                    );
                }
                attr_set_u32(out_type.as_ptr(), &MF_MT_AVG_BITRATE, config.bitrate_bps);
                set_common_video_attrs(
                    in_type.as_ptr(),
                    &MF_VIDEO_FORMAT_NV12,
                    frame_size,
                    frame_rate,
                );
                let vt = *(candidate.as_ptr() as *const *const *const c_void);
                let set_out = std::mem::transmute::<*const c_void, FnSetType>(*vt.add(16));
                let set_in = std::mem::transmute::<*const c_void, FnSetType>(*vt.add(15));
                let hr1 = set_out(candidate.as_ptr(), 0, out_type.as_ptr(), 0);
                let hr2 = if hr1 >= 0 {
                    set_in(candidate.as_ptr(), 0, in_type.as_ptr(), 0)
                } else {
                    hr1
                };
                if hr2 >= 0 {
                    selected = Some((candidate, codec_api));
                    break;
                }
                last_hr = Some(hr2);
            }
            drop(activates);

            let Some((mft, codec_api)) = selected else {
                let msg = match last_hr {
                    Some(hr) => format!(
                        "no MediaFoundation sync encoder MFT accepted type negotiation (last 0x{:08x})",
                        hr as u32
                    ),
                    None => "failed to activate any MediaFoundation sync encoder MFT".to_string(),
                };
                return Err(EncoderError::UnsupportedDevice(msg));
            };

            let vt = *(mft.as_ptr() as *const *const *const c_void);
            let get_out_info = std::mem::transmute::<*const c_void, FnGetOutInfo>(*vt.add(7));
            let proc_msg = std::mem::transmute::<*const c_void, FnProcMsg>(*vt.add(23));

            let mut info = MftOutputStreamInfo {
                flags: 0,
                size: 0,
                alignment: 0,
            };
            let _ = get_out_info(mft.as_ptr(), 0, &mut info);
            let _ = proc_msg(mft.as_ptr(), MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = proc_msg(mft.as_ptr(), MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            Ok(Self {
                fns,
                codec_api,
                mft,
                provides_samples: (info.flags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES) != 0,
                out_buf_size: info.size.max(config.width * config.height * 3 / 2),
                config,
                frame_index: 0,
                pending_idr: true,
            })
        }
    }

    unsafe fn request_hw_keyframe(&self) {
        if !self.codec_api.is_null() {
            unsafe {
                let _ = codec_api_set_u32(
                    self.codec_api.as_ptr(),
                    &CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME,
                    1,
                );
            }
        }
    }

    unsafe fn renegotiate_output_type(&mut self) -> Result<(), EncoderError> {
        unsafe {
            let vt = *(self.mft.as_ptr() as *const *const *const c_void);
            let get_out_avail = std::mem::transmute::<*const c_void, FnGetOutAvail>(*vt.add(14));
            let set_out = std::mem::transmute::<*const c_void, FnSetType>(*vt.add(16));
            let get_out_info = std::mem::transmute::<*const c_void, FnGetOutInfo>(*vt.add(7));

            let mut new_type = ComPtr::null();
            let hr = get_out_avail(self.mft.as_ptr(), 0, 0, new_type.as_mut_ptr());
            if hr < 0 || new_type.is_null() {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::GetOutputAvailableType failed (0x{:08x})",
                    hr as u32
                )));
            }
            let hr = set_out(self.mft.as_ptr(), 0, new_type.as_ptr(), 0);
            if hr < 0 {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::SetOutputType after STREAM_CHANGE failed (0x{:08x})",
                    hr as u32
                )));
            }
            let mut info = MftOutputStreamInfo {
                flags: 0,
                size: 0,
                alignment: 0,
            };
            let _ = get_out_info(self.mft.as_ptr(), 0, &mut info);
            self.provides_samples = (info.flags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES) != 0;
            self.out_buf_size = info
                .size
                .max(self.config.width * self.config.height * 3 / 2);
            Ok(())
        }
    }

    unsafe fn pull_output_once(&mut self) -> Result<(HResult, Vec<u8>), EncoderError> {
        unsafe {
            let mvt = *(self.mft.as_ptr() as *const *const *const c_void);
            let proc_out = std::mem::transmute::<*const c_void, FnProcOut>(*mvt.add(25));

            let mut owned_sample = ComPtr::null();
            if !self.provides_samples {
                let mut obuf = ComPtr::null();
                if (self.fns.mf_create_sample)(owned_sample.as_mut_ptr()) < 0
                    || owned_sample.is_null()
                    || (self.fns.mf_create_memory_buffer)(self.out_buf_size, obuf.as_mut_ptr()) < 0
                    || obuf.is_null()
                {
                    return Err(EncoderError::EncodeFailed(
                        "failed to allocate output IMFSample/IMFMediaBuffer".to_string(),
                    ));
                }
                let osvt = *(owned_sample.as_ptr() as *const *const *const c_void);
                let oadd = std::mem::transmute::<*const c_void, FnAddBuf>(*osvt.add(42));
                let hr_add = oadd(owned_sample.as_ptr(), obuf.as_ptr());
                if hr_add < 0 {
                    return Err(EncoderError::EncodeFailed(format!(
                        "IMFSample::AddBuffer(output) failed (0x{:08x})",
                        hr_add as u32
                    )));
                }
            }

            let mut odb = MftOutputDataBuffer {
                stream_id: 0,
                sample: owned_sample.as_ptr(),
                status: 0,
                events: ptr::null_mut(),
            };
            let mut status = 0u32;
            let hr_out = proc_out(self.mft.as_ptr(), 0, 1, &mut odb, &mut status);

            let mut bytes = Vec::new();
            let mut read_err = None;
            if hr_out >= 0 && !odb.sample.is_null() {
                let osvt = *(odb.sample as *const *const *const c_void);
                let to_contig = std::mem::transmute::<*const c_void, FnToContig>(*osvt.add(41));
                let mut cbuf = ComPtr::null();
                let hr_c = to_contig(odb.sample, cbuf.as_mut_ptr());
                if hr_c < 0 || cbuf.is_null() {
                    read_err = Some(EncoderError::EncodeFailed(format!(
                        "IMFSample::ConvertToContiguousBuffer failed (0x{:08x})",
                        hr_c as u32
                    )));
                } else {
                    let cbvt = *(cbuf.as_ptr() as *const *const *const c_void);
                    let clock = std::mem::transmute::<*const c_void, FnLockBuf>(*cbvt.add(3));
                    let cunlock = std::mem::transmute::<*const c_void, FnUnlockBuf>(*cbvt.add(4));
                    let mut ptr_out: *mut u8 = ptr::null_mut();
                    let mut cur_len = 0u32;
                    let hr_lock = clock(cbuf.as_ptr(), &mut ptr_out, ptr::null_mut(), &mut cur_len);
                    if hr_lock < 0 || (cur_len > 0 && ptr_out.is_null()) {
                        if hr_lock >= 0 {
                            let _ = cunlock(cbuf.as_ptr());
                        }
                        read_err = Some(EncoderError::EncodeFailed(format!(
                            "IMFMediaBuffer::Lock(output) failed (0x{:08x})",
                            hr_lock as u32
                        )));
                    } else {
                        if cur_len > 0 {
                            bytes.extend_from_slice(std::slice::from_raw_parts(
                                ptr_out,
                                cur_len as usize,
                            ));
                        }
                        let _ = cunlock(cbuf.as_ptr());
                    }
                }
            }
            com_release(odb.events);
            if !odb.sample.is_null() && odb.sample != owned_sample.as_ptr() {
                com_release(odb.sample);
            }
            drop(owned_sample);

            if let Some(err) = read_err {
                return Err(err);
            }
            Ok((hr_out, bytes))
        }
    }

    fn encode_nv12(&mut self, nv12: &[u8], force_idr: bool) -> Result<EncodedPacket, EncoderError> {
        if force_idr {
            self.pending_idr = true;
        }
        let expected = (self.config.width as usize) * (self.config.height as usize) * 3 / 2;
        if nv12.len() < expected {
            return Err(EncoderError::InvalidConfig(
                "nv12 buffer smaller than width*height*3/2".to_string(),
            ));
        }

        let is_idr = self.pending_idr || self.frame_index == 0;
        if is_idr {
            self.pending_idr = true;
        }
        let dur = 10_000_000i64 / i64::from(self.config.fps.max(1));
        let pts = self.frame_index * dur;

        let data = unsafe {
            if is_idr {
                self.request_hw_keyframe();
            }

            let mut sample = ComPtr::null();
            let mut buf = ComPtr::null();
            if (self.fns.mf_create_sample)(sample.as_mut_ptr()) < 0
                || sample.is_null()
                || (self.fns.mf_create_memory_buffer)(expected as u32, buf.as_mut_ptr()) < 0
                || buf.is_null()
            {
                return Err(EncoderError::EncodeFailed(
                    "failed to create input IMFSample/IMFMediaBuffer".to_string(),
                ));
            }
            let bvt = *(buf.as_ptr() as *const *const *const c_void);
            let lock = std::mem::transmute::<*const c_void, FnLockBuf>(*bvt.add(3));
            let unlock = std::mem::transmute::<*const c_void, FnUnlockBuf>(*bvt.add(4));
            let set_len = std::mem::transmute::<*const c_void, FnSetLen>(*bvt.add(6));

            let mut dst: *mut u8 = ptr::null_mut();
            let mut max_len = 0u32;
            let hr_lock = lock(buf.as_ptr(), &mut dst, &mut max_len, ptr::null_mut());
            if hr_lock < 0 || dst.is_null() || (max_len as usize) < expected {
                if hr_lock >= 0 {
                    let _ = unlock(buf.as_ptr());
                }
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFMediaBuffer::Lock(input) failed (0x{:08x})",
                    hr_lock as u32
                )));
            }
            ptr::copy_nonoverlapping(nv12.as_ptr(), dst, expected);
            let _ = unlock(buf.as_ptr());
            let hr_len = set_len(buf.as_ptr(), expected as u32);
            if hr_len < 0 {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFMediaBuffer::SetCurrentLength failed (0x{:08x})",
                    hr_len as u32
                )));
            }

            let svt = *(sample.as_ptr() as *const *const *const c_void);
            let add_buf = std::mem::transmute::<*const c_void, FnAddBuf>(*svt.add(42));
            let set_time = std::mem::transmute::<*const c_void, FnSetI64>(*svt.add(36));
            let set_dur = std::mem::transmute::<*const c_void, FnSetI64>(*svt.add(38));
            let hr_add = add_buf(sample.as_ptr(), buf.as_ptr());
            if hr_add < 0 {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFSample::AddBuffer(input) failed (0x{:08x})",
                    hr_add as u32
                )));
            }
            let _ = set_time(sample.as_ptr(), pts);
            let _ = set_dur(sample.as_ptr(), dur);
            drop(buf);

            let mvt = *(self.mft.as_ptr() as *const *const *const c_void);
            let proc_in = std::mem::transmute::<*const c_void, FnProcIn>(*mvt.add(24));

            let mut hr_in = proc_in(self.mft.as_ptr(), 0, sample.as_ptr(), 0);
            if hr_in == MF_E_NOTACCEPTING {
                self.pending_idr = true;
                let (drain_hr, _) = self.pull_output_once()?;
                if drain_hr == MF_E_TRANSFORM_STREAM_CHANGE {
                    self.renegotiate_output_type()?;
                    let _ = self.pull_output_once()?;
                }
                self.request_hw_keyframe();
                hr_in = proc_in(self.mft.as_ptr(), 0, sample.as_ptr(), 0);
            }
            drop(sample);
            if hr_in < 0 {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::ProcessInput failed (0x{:08x})",
                    hr_in as u32
                )));
            }
            self.frame_index += 1;

            let (mut hr_out, mut bytes) = match self.pull_output_once() {
                Ok(out) => out,
                Err(err) => {
                    self.pending_idr = true;
                    return Err(err);
                }
            };
            if hr_out == MF_E_TRANSFORM_STREAM_CHANGE {
                if let Err(err) = self.renegotiate_output_type() {
                    self.pending_idr = true;
                    return Err(err);
                }
                let retry = match self.pull_output_once() {
                    Ok(out) => out,
                    Err(err) => {
                        self.pending_idr = true;
                        return Err(err);
                    }
                };
                hr_out = retry.0;
                bytes = retry.1;
            }
            if hr_out == MF_E_TRANSFORM_NEED_MORE_INPUT {
                self.pending_idr = true;
                return Err(EncoderError::EncodeFailed(
                    "IMFTransform::ProcessOutput returned MF_E_TRANSFORM_NEED_MORE_INPUT"
                        .to_string(),
                ));
            }
            if hr_out < 0 {
                self.pending_idr = true;
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::ProcessOutput failed (0x{:08x})",
                    hr_out as u32
                )));
            }
            if bytes.is_empty() {
                self.pending_idr = true;
                return Err(EncoderError::EncodeFailed(
                    "IMFTransform::ProcessOutput produced empty bitstream".to_string(),
                ));
            }
            bytes
        };

        let actual_keyframe = annex_b_contains_idr(&data, self.config.codec);
        if actual_keyframe {
            self.pending_idr = false;
        } else if is_idr {
            self.pending_idr = true;
        }
        Ok(EncodedPacket {
            data,
            is_keyframe: actual_keyframe,
            codec: self.config.codec,
            backend: EncoderBackendKind::MediaFoundation,
        })
    }
}

impl Drop for MfInner<'_> {
    fn drop(&mut self) {
        if !self.mft.is_null() {
            unsafe {
                let vt = *(self.mft.as_ptr() as *const *const *const c_void);
                let proc_msg = std::mem::transmute::<*const c_void, FnProcMsg>(*vt.add(23));
                let _ = proc_msg(self.mft.as_ptr(), MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            }
        }
    }
}

pub fn probe_mediafoundation_available() -> bool {
    let Ok(handle) = std::thread::Builder::new()
        .name("m4d-mf-probe".to_string())
        .spawn(|| {
            let Ok(fns) = MfFns::load() else {
                return false;
            };
            let Ok(_com) = ComInitGuard::init_mta(&fns) else {
                return false;
            };
            let Ok(_mf) = MfSessionGuard::startup(&fns) else {
                return false;
            };
            let cfg = EncoderConfig {
                width: 256,
                height: 128,
                fps: 30,
                bitrate_bps: 2_000_000,
                codec: VideoCodec::H264,
                zstd_level: 1,
            };
            MfInner::new(&fns, cfg).is_ok()
        })
    else {
        return false;
    };
    handle.join().unwrap_or(false)
}

pub struct MediaFoundationEncoder {
    tx: Option<mpsc::Sender<MfCommand>>,
    worker: Option<JoinHandle<()>>,
    scratch_nv12: Vec<u8>,
    expected_nv12: usize,
    codec: VideoCodec,
}

impl MediaFoundationEncoder {
    pub fn new(config: EncoderConfig) -> Result<Self, EncoderError> {
        config.validate()?;
        if config.codec == VideoCodec::LosslessZstd {
            return Err(EncoderError::InvalidConfig(
                "MediaFoundation does not encode LosslessZstd".to_string(),
            ));
        }
        let expected_nv12 = (config.width as usize) * (config.height as usize) * 3 / 2;
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), EncoderError>>(1);
        let (cmd_tx, cmd_rx) = mpsc::channel::<MfCommand>();
        let worker = std::thread::Builder::new()
            .name("m4d-mf-enc".to_string())
            .spawn(move || {
                let fns = match MfFns::load() {
                    Ok(fns) => fns,
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                        return;
                    }
                };
                let _com = match ComInitGuard::init_mta(&fns) {
                    Ok(guard) => guard,
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                        return;
                    }
                };
                let _mf = match MfSessionGuard::startup(&fns) {
                    Ok(guard) => guard,
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                        return;
                    }
                };
                let mut inner = match MfInner::new(&fns, config) {
                    Ok(inner) => inner,
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                        return;
                    }
                };
                if init_tx.send(Ok(())).is_err() {
                    return;
                }
                while let Ok(cmd) = cmd_rx.recv() {
                    match cmd {
                        MfCommand::Encode {
                            nv12,
                            force_idr,
                            reply,
                        } => {
                            let res = inner.encode_nv12(&nv12, force_idr);
                            let _ = reply.send((nv12, res));
                        }
                        MfCommand::ForceIdr => {
                            inner.pending_idr = true;
                        }
                        MfCommand::Shutdown => break,
                    }
                }
            })
            .map_err(|e| {
                EncoderError::EncodeFailed(format!("failed to spawn MediaFoundation worker: {e}"))
            })?;

        let init_res = match init_rx.recv() {
            Ok(res) => res,
            Err(_) => Err(EncoderError::EncodeFailed(
                "MediaFoundation worker exited during initialization".to_string(),
            )),
        };
        if let Err(err) = init_res {
            let _ = worker.join();
            return Err(err);
        }

        Ok(Self {
            tx: Some(cmd_tx),
            worker: Some(worker),
            scratch_nv12: Vec::with_capacity(expected_nv12),
            expected_nv12,
            codec: config.codec,
        })
    }
}

impl Drop for MediaFoundationEncoder {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(MfCommand::Shutdown);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl VideoEncoder for MediaFoundationEncoder {
    fn backend(&self) -> EncoderBackendKind {
        EncoderBackendKind::MediaFoundation
    }

    fn codec(&self) -> VideoCodec {
        self.codec
    }

    fn encode_nv12(&mut self, nv12: &[u8], force_idr: bool) -> Result<EncodedPacket, EncoderError> {
        if nv12.len() < self.expected_nv12 {
            return Err(EncoderError::InvalidConfig(
                "nv12 buffer smaller than width*height*3/2".to_string(),
            ));
        }
        let mut buf = std::mem::take(&mut self.scratch_nv12);
        buf.clear();
        buf.extend_from_slice(&nv12[..self.expected_nv12]);
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let Some(tx) = self.tx.as_ref() else {
            self.scratch_nv12 = buf;
            return Err(EncoderError::EncodeFailed(
                "MediaFoundation encoder worker stopped".to_string(),
            ));
        };
        if tx
            .send(MfCommand::Encode {
                nv12: buf,
                force_idr,
                reply: reply_tx,
            })
            .is_err()
        {
            return Err(EncoderError::EncodeFailed(
                "MediaFoundation encoder worker stopped".to_string(),
            ));
        }
        match reply_rx.recv() {
            Ok((returned_buf, res)) => {
                self.scratch_nv12 = returned_buf;
                res
            }
            Err(_) => Err(EncoderError::EncodeFailed(
                "MediaFoundation encoder worker exited during encode".to_string(),
            )),
        }
    }

    fn reconfigure(&mut self, config: EncoderConfig) -> Result<(), EncoderError> {
        let replacement = Self::new(config)?;
        *self = replacement;
        Ok(())
    }

    fn force_idr(&mut self) {
        if let Some(tx) = self.tx.as_ref() {
            let _ = tx.send(MfCommand::ForceIdr);
        }
    }
}
