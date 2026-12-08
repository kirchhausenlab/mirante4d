#![allow(unsafe_code)]

use crate::mediafoundation_ffi::{
    CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME, CODECAPI_AV_LOW_LATENCY_MODE, ComPtr, HResult,
    IID_ICODEC_API, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_MEDIA_TYPE_VIDEO, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX,
    MF_VERSION, MF_VIDEO_FORMAT_H264, MF_VIDEO_FORMAT_HEVC, MF_VIDEO_FORMAT_NV12,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MfFns,
    MftOutputDataBuffer, MftOutputStreamInfo, VariantBool, VariantU32, attr_set_guid, attr_set_u32,
    attr_set_u64, com_query_interface, com_release,
};
use crate::{
    EncodedPacket, EncoderBackendKind, EncoderConfig, EncoderError, VideoCodec, VideoEncoder,
    annex_b_contains_idr,
};
use std::ffi::c_void;
use std::ptr;

struct MfSessionGuard<'a> {
    fns: &'a MfFns,
    armed: bool,
}

impl<'a> MfSessionGuard<'a> {
    fn startup(fns: &'a MfFns) -> Result<Self, EncoderError> {
        let hr = unsafe { (fns.mf_startup)(MF_VERSION, 0) };
        if hr < 0 {
            return Err(EncoderError::UnsupportedDevice(format!(
                "MFStartup failed (0x{:08x})",
                hr as u32
            )));
        }
        Ok(Self { fns, armed: true })
    }

    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for MfSessionGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            unsafe {
                let _ = (self.fns.mf_shutdown)();
            }
            self.armed = false;
        }
    }
}

pub fn probe_mediafoundation_available() -> bool {
    let Ok(fns) = MfFns::load() else {
        return false;
    };
    let Ok(_guard) = MfSessionGuard::startup(&fns) else {
        return false;
    };
    fns.activate_sync_encoder(VideoCodec::H264).is_ok()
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
        let mf_guard = MfSessionGuard::startup(&fns)?;
        let mft = fns.activate_sync_encoder(config.codec)?;

        let out_sub = match config.codec {
            VideoCodec::H264 => MF_VIDEO_FORMAT_H264,
            VideoCodec::Hevc => MF_VIDEO_FORMAT_HEVC,
            VideoCodec::LosslessZstd => unreachable!(),
        };
        let frame_size = (u64::from(config.width) << 32) | u64::from(config.height);
        let frame_rate = (u64::from(config.fps) << 32) | 1u64;

        let mut out_type = ComPtr::null();
        let mut in_type = ComPtr::null();
        unsafe {
            if (fns.mf_create_media_type)(out_type.as_mut_ptr()) < 0
                || out_type.is_null()
                || (fns.mf_create_media_type)(in_type.as_mut_ptr()) < 0
                || in_type.is_null()
            {
                return Err(EncoderError::EncodeFailed(
                    "MFCreateMediaType failed".to_string(),
                ));
            }
            attr_set_guid(out_type.as_ptr(), &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
            attr_set_guid(out_type.as_ptr(), &MF_MT_SUBTYPE, &out_sub);
            attr_set_u32(out_type.as_ptr(), &MF_MT_AVG_BITRATE, config.bitrate_bps);
            attr_set_u32(out_type.as_ptr(), &MF_MT_INTERLACE_MODE, 2);
            attr_set_u64(out_type.as_ptr(), &MF_MT_FRAME_SIZE, frame_size);
            attr_set_u64(out_type.as_ptr(), &MF_MT_FRAME_RATE, frame_rate);
            attr_set_u32(out_type.as_ptr(), &MF_MT_VIDEO_NOMINAL_RANGE, 1);
            attr_set_u32(out_type.as_ptr(), &MF_MT_VIDEO_PRIMARIES, 2);
            attr_set_u32(out_type.as_ptr(), &MF_MT_TRANSFER_FUNCTION, 5);
            attr_set_u32(out_type.as_ptr(), &MF_MT_YUV_MATRIX, 1);

            attr_set_guid(in_type.as_ptr(), &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
            attr_set_guid(in_type.as_ptr(), &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_NV12);
            attr_set_u32(in_type.as_ptr(), &MF_MT_INTERLACE_MODE, 2);
            attr_set_u64(in_type.as_ptr(), &MF_MT_FRAME_SIZE, frame_size);
            attr_set_u64(in_type.as_ptr(), &MF_MT_FRAME_RATE, frame_rate);
            attr_set_u32(in_type.as_ptr(), &MF_MT_VIDEO_NOMINAL_RANGE, 1);
            attr_set_u32(in_type.as_ptr(), &MF_MT_VIDEO_PRIMARIES, 2);
            attr_set_u32(in_type.as_ptr(), &MF_MT_TRANSFER_FUNCTION, 5);
            attr_set_u32(in_type.as_ptr(), &MF_MT_YUV_MATRIX, 1);

            let vt = *(mft.as_ptr() as *const *const *const c_void);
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

            let hr1 = set_out(mft.as_ptr(), 0, out_type.as_ptr(), 0);
            let hr2 = if hr1 >= 0 {
                set_in(mft.as_ptr(), 0, in_type.as_ptr(), 0)
            } else {
                hr1
            };
            drop(out_type);
            drop(in_type);
            if hr2 < 0 {
                return Err(EncoderError::UnsupportedDevice(format!(
                    "IMFTransform type negotiation failed (0x{:08x})",
                    hr2 as u32
                )));
            }

            let codec_api = ComPtr(com_query_interface(mft.as_ptr(), &IID_ICODEC_API));
            if !codec_api.is_null() {
                let api_vt = *(codec_api.as_ptr() as *const *const *const c_void);
                let set_val: unsafe extern "system" fn(
                    *mut c_void,
                    *const crate::mediafoundation_ffi::Guid,
                    *const c_void,
                ) -> HResult = std::mem::transmute(*api_vt.add(9));
                let low_lat = VariantBool {
                    vt: 11,
                    r1: 0,
                    r2: 0,
                    r3: 0,
                    val: -1,
                    pad1: [0; 3],
                    pad2: 0,
                };
                let _ = set_val(
                    codec_api.as_ptr(),
                    &CODECAPI_AV_LOW_LATENCY_MODE,
                    (&low_lat as *const VariantBool) as *const c_void,
                );
            }
            let mut info = MftOutputStreamInfo {
                flags: 0,
                size: 0,
                alignment: 0,
            };
            let _ = get_out_info(mft.as_ptr(), 0, &mut info);
            let _ = proc_msg(mft.as_ptr(), MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
            let _ = proc_msg(mft.as_ptr(), MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

            mf_guard.disarm();
            Ok(Self {
                fns,
                mft: mft.into_raw(),
                codec_api: codec_api.into_raw(),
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
                let api_vt = *(self.codec_api as *const *const *const c_void);
                let set_val: unsafe extern "system" fn(
                    *mut c_void,
                    *const crate::mediafoundation_ffi::Guid,
                    *const c_void,
                ) -> HResult = std::mem::transmute(*api_vt.add(9));
                let one = VariantU32 {
                    vt: 19,
                    r1: 0,
                    r2: 0,
                    r3: 0,
                    val: 1,
                    pad1: 0,
                    pad2: 0,
                };
                let _ = set_val(
                    self.codec_api,
                    &CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME,
                    (&one as *const VariantU32) as *const c_void,
                );
            }
        }
    }

    unsafe fn renegotiate_output_type(&mut self) -> Result<(), EncoderError> {
        unsafe {
            let vt = *(self.mft as *const *const *const c_void);
            let get_out_avail: unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                *mut *mut c_void,
            ) -> HResult = std::mem::transmute(*vt.add(14));
            let set_out: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
                std::mem::transmute(*vt.add(16));
            let get_out_info: unsafe extern "system" fn(
                *mut c_void,
                u32,
                *mut MftOutputStreamInfo,
            ) -> HResult = std::mem::transmute(*vt.add(7));

            let mut new_type = ComPtr::null();
            let hr = get_out_avail(self.mft, 0, 0, new_type.as_mut_ptr());
            if hr < 0 || new_type.is_null() {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::GetOutputAvailableType failed (0x{:08x})",
                    hr as u32
                )));
            }
            let hr = set_out(self.mft, 0, new_type.as_ptr(), 0);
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
            let _ = get_out_info(self.mft, 0, &mut info);
            self.provides_samples = (info.flags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES) != 0;
            self.out_buf_size = info
                .size
                .max(self.config.width * self.config.height * 3 / 2);
            Ok(())
        }
    }

    unsafe fn pull_output_once(&mut self) -> Result<(HResult, Vec<u8>), EncoderError> {
        unsafe {
            let mvt = *(self.mft as *const *const *const c_void);
            let proc_out: unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                *mut MftOutputDataBuffer,
                *mut u32,
            ) -> HResult = std::mem::transmute(*mvt.add(25));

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
                let oadd: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult =
                    std::mem::transmute(*osvt.add(42));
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
            let hr_out = proc_out(self.mft, 0, 1, &mut odb, &mut status);

            let mut bytes = Vec::new();
            let mut read_err = None;
            if hr_out >= 0 && !odb.sample.is_null() {
                let osvt = *(odb.sample as *const *const *const c_void);
                let to_contig: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HResult =
                    std::mem::transmute(*osvt.add(41));
                let mut cbuf = ComPtr::null();
                let hr_c = to_contig(odb.sample, cbuf.as_mut_ptr());
                if hr_c < 0 || cbuf.is_null() {
                    read_err = Some(EncoderError::EncodeFailed(format!(
                        "IMFSample::ConvertToContiguousBuffer failed (0x{:08x})",
                        hr_c as u32
                    )));
                } else {
                    let cbvt = *(cbuf.as_ptr() as *const *const *const c_void);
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
            let add_buf: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult =
                std::mem::transmute(*svt.add(42));
            let set_time: unsafe extern "system" fn(*mut c_void, i64) -> HResult =
                std::mem::transmute(*svt.add(36));
            let set_dur: unsafe extern "system" fn(*mut c_void, i64) -> HResult =
                std::mem::transmute(*svt.add(38));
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

            let mvt = *(self.mft as *const *const *const c_void);
            let proc_in: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> HResult =
                std::mem::transmute(*mvt.add(24));

            let mut hr_in = proc_in(self.mft, 0, sample.as_ptr(), 0);
            if hr_in == MF_E_NOTACCEPTING {
                self.pending_idr = true;
                let (drain_hr, _) = self.pull_output_once()?;
                if drain_hr == MF_E_TRANSFORM_STREAM_CHANGE {
                    self.renegotiate_output_type()?;
                    let _ = self.pull_output_once()?;
                }
                self.request_hw_keyframe();
                hr_in = proc_in(self.mft, 0, sample.as_ptr(), 0);
            }
            drop(sample);
            if hr_in < 0 {
                return Err(EncoderError::EncodeFailed(format!(
                    "IMFTransform::ProcessInput failed (0x{:08x})",
                    hr_in as u32
                )));
            }

            let pull_res = (|| -> Result<Vec<u8>, EncoderError> {
                let (mut hr_out, mut bytes) = unsafe { self.pull_output_once()? };
                if hr_out == MF_E_TRANSFORM_STREAM_CHANGE {
                    unsafe { self.renegotiate_output_type()? };
                    let retry = unsafe { self.pull_output_once()? };
                    hr_out = retry.0;
                    bytes = retry.1;
                }
                if hr_out == MF_E_TRANSFORM_NEED_MORE_INPUT {
                    return Err(EncoderError::EncodeFailed(
                        "IMFTransform::ProcessOutput returned MF_E_TRANSFORM_NEED_MORE_INPUT"
                            .to_string(),
                    ));
                }
                if hr_out < 0 {
                    return Err(EncoderError::EncodeFailed(format!(
                        "IMFTransform::ProcessOutput failed (0x{:08x})",
                        hr_out as u32
                    )));
                }
                if bytes.is_empty() {
                    return Err(EncoderError::EncodeFailed(
                        "IMFTransform::ProcessOutput produced empty bitstream".to_string(),
                    ));
                }
                Ok(bytes)
            })();
            match pull_res {
                Ok(bytes) => bytes,
                Err(err) => {
                    self.pending_idr = true;
                    return Err(err);
                }
            }
        };

        let actual_keyframe = annex_b_contains_idr(&data, self.config.codec);
        if actual_keyframe {
            self.pending_idr = false;
        } else if is_idr {
            self.pending_idr = true;
        }
        self.frame_index += 1;
        Ok(EncodedPacket {
            data,
            is_keyframe: actual_keyframe,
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
