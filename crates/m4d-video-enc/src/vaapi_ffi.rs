#![allow(unsafe_code)]

use crate::{EncoderError, VideoCodec};
use libloading::Library;
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;

pub type VaDisplay = *mut c_void;
pub type VaStatus = c_int;
pub type VaConfigId = c_uint;
pub type VaContextId = c_uint;
pub type VaSurfaceId = c_uint;
pub type VaBufferId = c_uint;
pub type VaImageId = c_uint;

pub const VA_STATUS_SUCCESS: VaStatus = 0;
pub const VA_INVALID_ID: c_uint = 0xFFFF_FFFF;

pub const VA_PROFILE_H264_MAIN: c_int = 6;
pub const VA_PROFILE_H264_HIGH: c_int = 7;
pub const VA_PROFILE_HEVC_MAIN: c_int = 17;

pub const VA_ENTRYPOINT_ENC_SLICE: c_int = 6;
pub const VA_ENTRYPOINT_ENC_SLICE_LP: c_int = 8;

pub const VA_RT_FORMAT_YUV420: c_uint = 0x0000_0001;
pub const VA_CONFIG_ATTRIB_RT_FORMAT: c_int = 0;
pub const VA_CONFIG_ATTRIB_RATE_CONTROL: c_int = 1;
pub const VA_CONFIG_ATTRIB_ENC_PACKED_HEADERS: c_int = 10;
pub const VA_RC_CBR: c_uint = 0x0000_0002;
pub const VA_RC_CQP: c_uint = 0x0000_0010;
pub const VA_ENC_PACKED_HEADER_SEQUENCE: c_uint = 0x0000_0001;
pub const VA_ENC_PACKED_HEADER_PICTURE: c_uint = 0x0000_0002;

pub const VA_PROGRESSIVE: c_int = 0x1;

pub const VA_ENC_CODED_BUFFER_TYPE: c_int = 21;
pub const VA_ENC_SEQUENCE_PARAMETER_BUFFER_TYPE: c_int = 22;
pub const VA_ENC_PICTURE_PARAMETER_BUFFER_TYPE: c_int = 23;
pub const VA_ENC_SLICE_PARAMETER_BUFFER_TYPE: c_int = 24;
pub const VA_ENC_PACKED_HEADER_PARAMETER_BUFFER_TYPE: c_int = 25;
pub const VA_ENC_PACKED_HEADER_DATA_BUFFER_TYPE: c_int = 26;
pub const VA_ENC_MISC_PARAMETER_BUFFER_TYPE: c_int = 27;

pub const VA_ENC_MISC_PARAMETER_TYPE_RATE_CONTROL: c_int = 1;
pub const VA_ENC_MISC_PARAMETER_TYPE_FRAMERATE: c_int = 0;

pub const VA_FOURCC_NV12: c_uint = 0x3231_564E;
pub const VA_PICTURE_H264_INVALID: c_uint = 0x0000_0001;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaConfigAttrib {
    pub attrib_type: c_int,
    pub value: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaImageFormat {
    pub fourcc: c_uint,
    pub byte_order: c_uint,
    pub bits_per_pixel: c_uint,
    pub depth: c_uint,
    pub red_mask: c_uint,
    pub green_mask: c_uint,
    pub blue_mask: c_uint,
    pub alpha_mask: c_uint,
    pub va_reserved: [c_uint; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaImage {
    pub image_id: VaImageId,
    pub format: VaImageFormat,
    pub buf: VaBufferId,
    pub width: u16,
    pub height: u16,
    pub data_size: c_uint,
    pub num_planes: c_uint,
    pub pitches: [c_uint; 3],
    pub offsets: [c_uint; 3],
    pub num_palette_entries: c_int,
    pub entry_bytes: c_int,
    pub component_order: [i8; 4],
    pub va_reserved: [c_uint; 4],
}

#[repr(C)]
pub struct VaCodedBufferSegment {
    pub size: c_uint,
    pub bit_offset: c_uint,
    pub status: c_uint,
    pub reserved: c_uint,
    pub buf: *mut c_void,
    pub next: *mut VaCodedBufferSegment,
    pub va_reserved: [c_uint; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaPictureH264 {
    pub picture_id: VaSurfaceId,
    pub frame_idx: c_uint,
    pub flags: c_uint,
    pub top_field_order_cnt: c_int,
    pub bottom_field_order_cnt: c_int,
    pub va_reserved: [c_uint; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VaEncSeqParamH264 {
    pub seq_parameter_set_id: u8,
    pub level_idc: u8,
    pub intra_period: c_uint,
    pub intra_idr_period: c_uint,
    pub ip_period: c_uint,
    pub bits_per_second: c_uint,
    pub max_num_ref_frames: c_uint,
    pub picture_width_in_mbs: u16,
    pub picture_height_in_mbs: u16,
    pub seq_fields: c_uint,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub num_ref_frames_in_pic_order_cnt_cycle: u8,
    pub offset_for_non_ref_pic: c_int,
    pub offset_for_top_to_bottom_field: c_int,
    pub offset_for_ref_frame: [c_int; 256],
    pub frame_cropping_flag: u8,
    pub frame_crop_left_offset: c_uint,
    pub frame_crop_right_offset: c_uint,
    pub frame_crop_top_offset: c_uint,
    pub frame_crop_bottom_offset: c_uint,
    pub vui_parameters_present_flag: u8,
    pub vui_fields: c_uint,
    pub aspect_ratio_idc: u8,
    pub sar_width: c_uint,
    pub sar_height: c_uint,
    pub num_units_in_tick: c_uint,
    pub time_scale: c_uint,
    pub va_reserved: [c_uint; 4],
}

impl Default for VaEncSeqParamH264 {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VaEncPicParamH264 {
    pub curr_pic: VaPictureH264,
    pub reference_frames: [VaPictureH264; 16],
    pub coded_buf: VaBufferId,
    pub pic_parameter_set_id: u8,
    pub seq_parameter_set_id: u8,
    pub last_picture: u8,
    pub frame_num: u16,
    pub pic_init_qp: u8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub chroma_qp_index_offset: i8,
    pub second_chroma_qp_index_offset: i8,
    pub pic_fields: c_uint,
    pub va_reserved: [c_uint; 4],
}

impl Default for VaEncPicParamH264 {
    fn default() -> Self {
        let mut s: Self = unsafe { std::mem::zeroed() };
        for r in &mut s.reference_frames {
            r.picture_id = VA_INVALID_ID;
            r.flags = VA_PICTURE_H264_INVALID;
        }
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VaEncSliceParamH264 {
    pub macroblock_address: c_uint,
    pub num_macroblocks: c_uint,
    pub macroblock_info: VaBufferId,
    pub slice_type: u8,
    pub pic_parameter_set_id: u8,
    pub idr_pic_id: u16,
    pub pic_order_cnt_lsb: u16,
    pub delta_pic_order_cnt_bottom: c_int,
    pub delta_pic_order_cnt: [c_int; 2],
    pub direct_spatial_mv_pred_flag: u8,
    pub num_ref_idx_active_override_flag: u8,
    pub num_ref_idx_l0_active_minus1: u8,
    pub num_ref_idx_l1_active_minus1: u8,
    pub ref_pic_list0: [VaPictureH264; 32],
    pub ref_pic_list1: [VaPictureH264; 32],
    pub luma_log2_weight_denom: u8,
    pub chroma_log2_weight_denom: u8,
    pub luma_weight_l0_flag: u8,
    pub luma_weight_l0: [i16; 32],
    pub luma_offset_l0: [i16; 32],
    pub chroma_weight_l0_flag: u8,
    pub chroma_weight_l0: [[i16; 2]; 32],
    pub chroma_offset_l0: [[i16; 2]; 32],
    pub luma_weight_l1_flag: u8,
    pub luma_weight_l1: [i16; 32],
    pub luma_offset_l1: [i16; 32],
    pub chroma_weight_l1_flag: u8,
    pub chroma_weight_l1: [[i16; 2]; 32],
    pub chroma_offset_l1: [[i16; 2]; 32],
    pub cabac_init_idc: u8,
    pub slice_qp_delta: i8,
    pub disable_deblocking_filter_idc: u8,
    pub slice_alpha_c0_offset_div2: i8,
    pub slice_beta_offset_div2: i8,
    pub va_reserved: [c_uint; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaEncPackedHeaderParamBuffer {
    pub header_type: c_uint,
    pub bit_length: c_uint,
    pub has_emulation_bytes: u8,
    pub va_reserved: [c_uint; 4],
}

impl Default for VaEncSliceParamH264 {
    fn default() -> Self {
        let mut s: Self = unsafe { std::mem::zeroed() };
        s.macroblock_info = VA_INVALID_ID;
        for r in &mut s.ref_pic_list0 {
            r.picture_id = VA_INVALID_ID;
            r.flags = VA_PICTURE_H264_INVALID;
        }
        for r in &mut s.ref_pic_list1 {
            r.picture_id = VA_INVALID_ID;
            r.flags = VA_PICTURE_H264_INVALID;
        }
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaEncMiscRateControl {
    pub misc_type: c_int,
    pub bits_per_second: c_uint,
    pub target_percentage: c_uint,
    pub window_size: c_uint,
    pub initial_qp: c_uint,
    pub min_qp: c_uint,
    pub basic_unit_size: c_uint,
    pub rc_flags: c_uint,
    pub icq_quality_factor: c_uint,
    pub max_qp: c_uint,
    pub quality_factor: c_uint,
    pub target_frame_size: c_uint,
    pub va_reserved: [c_uint; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaEncMiscFrameRate {
    pub misc_type: c_int,
    pub framerate: c_uint,
    pub framerate_flags: c_uint,
    pub va_reserved: [c_uint; 4],
}

const _: () = {
    assert!(VA_ENC_MISC_PARAMETER_TYPE_FRAMERATE == 0);
    assert!(VA_ENC_MISC_PARAMETER_TYPE_RATE_CONTROL == 1);
    assert!(std::mem::size_of::<VaPictureH264>() == 36);
    assert!(std::mem::size_of::<VaEncSeqParamH264>() == 1132);
    assert!(std::mem::size_of::<VaEncPicParamH264>() == 648);
    assert!(std::mem::size_of::<VaEncSliceParamH264>() == 3140);
    assert!(std::mem::size_of::<VaEncPackedHeaderParamBuffer>() == 28);
    assert!(std::mem::size_of::<VaEncMiscRateControl>() == 64);
    assert!(std::mem::size_of::<VaEncMiscFrameRate>() == 28);
};

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<VaCodedBufferSegment>() == 48);

pub type FnVaGetDisplayDrm = unsafe extern "C" fn(fd: c_int) -> VaDisplay;
pub type FnVaInitialize =
    unsafe extern "C" fn(dpy: VaDisplay, major: *mut c_int, minor: *mut c_int) -> VaStatus;
pub type FnVaTerminate = unsafe extern "C" fn(dpy: VaDisplay) -> VaStatus;
pub type FnVaQueryConfigEntrypoints = unsafe extern "C" fn(
    dpy: VaDisplay,
    profile: c_int,
    entrypoints: *mut c_int,
    num_entrypoints: *mut c_int,
) -> VaStatus;
pub type FnVaMaxNumEntrypoints = unsafe extern "C" fn(dpy: VaDisplay) -> c_int;
pub type FnVaGetConfigAttributes = unsafe extern "C" fn(
    dpy: VaDisplay,
    profile: c_int,
    entrypoint: c_int,
    attrib_list: *mut VaConfigAttrib,
    num_attribs: c_int,
) -> VaStatus;
pub type FnVaCreateConfig = unsafe extern "C" fn(
    dpy: VaDisplay,
    profile: c_int,
    entrypoint: c_int,
    attrib_list: *mut VaConfigAttrib,
    num_attribs: c_int,
    config_id: *mut VaConfigId,
) -> VaStatus;
pub type FnVaDestroyConfig =
    unsafe extern "C" fn(dpy: VaDisplay, config_id: VaConfigId) -> VaStatus;
pub type FnVaCreateSurfaces = unsafe extern "C" fn(
    dpy: VaDisplay,
    format: c_uint,
    width: c_uint,
    height: c_uint,
    surfaces: *mut VaSurfaceId,
    num_surfaces: c_uint,
    attrib_list: *mut c_void,
    num_attribs: c_uint,
) -> VaStatus;
pub type FnVaDestroySurfaces = unsafe extern "C" fn(
    dpy: VaDisplay,
    surfaces: *mut VaSurfaceId,
    num_surfaces: c_int,
) -> VaStatus;
pub type FnVaCreateContext = unsafe extern "C" fn(
    dpy: VaDisplay,
    config_id: VaConfigId,
    picture_width: c_int,
    picture_height: c_int,
    flag: c_int,
    render_targets: *mut VaSurfaceId,
    num_render_targets: c_int,
    context: *mut VaContextId,
) -> VaStatus;
pub type FnVaDestroyContext =
    unsafe extern "C" fn(dpy: VaDisplay, context: VaContextId) -> VaStatus;
pub type FnVaCreateBuffer = unsafe extern "C" fn(
    dpy: VaDisplay,
    context: VaContextId,
    buf_type: c_int,
    size: c_uint,
    num_elements: c_uint,
    data: *mut c_void,
    buf_id: *mut VaBufferId,
) -> VaStatus;
pub type FnVaDestroyBuffer = unsafe extern "C" fn(dpy: VaDisplay, buf_id: VaBufferId) -> VaStatus;
pub type FnVaMapBuffer =
    unsafe extern "C" fn(dpy: VaDisplay, buf_id: VaBufferId, pbuf: *mut *mut c_void) -> VaStatus;
pub type FnVaUnmapBuffer = unsafe extern "C" fn(dpy: VaDisplay, buf_id: VaBufferId) -> VaStatus;
pub type FnVaDeriveImage =
    unsafe extern "C" fn(dpy: VaDisplay, surface: VaSurfaceId, image: *mut VaImage) -> VaStatus;
pub type FnVaCreateImage = unsafe extern "C" fn(
    dpy: VaDisplay,
    format: *mut VaImageFormat,
    width: c_int,
    height: c_int,
    image: *mut VaImage,
) -> VaStatus;
pub type FnVaPutImage = unsafe extern "C" fn(
    dpy: VaDisplay,
    surface: VaSurfaceId,
    image: VaImageId,
    src_x: c_int,
    src_y: c_int,
    src_w: c_uint,
    src_h: c_uint,
    dest_x: c_int,
    dest_y: c_int,
    dest_w: c_uint,
    dest_h: c_uint,
) -> VaStatus;
pub type FnVaDestroyImage = unsafe extern "C" fn(dpy: VaDisplay, image: VaImageId) -> VaStatus;
pub type FnVaBeginPicture = unsafe extern "C" fn(
    dpy: VaDisplay,
    context: VaContextId,
    render_target: VaSurfaceId,
) -> VaStatus;
pub type FnVaRenderPicture = unsafe extern "C" fn(
    dpy: VaDisplay,
    context: VaContextId,
    buffers: *mut VaBufferId,
    num_buffers: c_int,
) -> VaStatus;
pub type FnVaEndPicture = unsafe extern "C" fn(dpy: VaDisplay, context: VaContextId) -> VaStatus;
pub type FnVaSyncSurface =
    unsafe extern "C" fn(dpy: VaDisplay, render_target: VaSurfaceId) -> VaStatus;
pub type FnVaErrorStr = unsafe extern "C" fn(error_status: VaStatus) -> *const c_char;

pub(crate) struct VaApiFns {
    _libva: Library,
    _libva_drm: Library,
    pub get_display_drm: FnVaGetDisplayDrm,
    pub initialize: FnVaInitialize,
    pub terminate: FnVaTerminate,
    pub query_config_entrypoints: FnVaQueryConfigEntrypoints,
    pub max_num_entrypoints: FnVaMaxNumEntrypoints,
    pub get_config_attributes: FnVaGetConfigAttributes,
    pub create_config: FnVaCreateConfig,
    pub destroy_config: FnVaDestroyConfig,
    pub create_surfaces: FnVaCreateSurfaces,
    pub destroy_surfaces: FnVaDestroySurfaces,
    pub create_context: FnVaCreateContext,
    pub destroy_context: FnVaDestroyContext,
    pub create_buffer: FnVaCreateBuffer,
    pub destroy_buffer: FnVaDestroyBuffer,
    pub map_buffer: FnVaMapBuffer,
    pub unmap_buffer: FnVaUnmapBuffer,
    pub derive_image: FnVaDeriveImage,
    pub create_image: FnVaCreateImage,
    pub put_image: FnVaPutImage,
    pub destroy_image: FnVaDestroyImage,
    pub begin_picture: FnVaBeginPicture,
    pub render_picture: FnVaRenderPicture,
    pub end_picture: FnVaEndPicture,
    pub sync_surface: FnVaSyncSurface,
    pub error_str: Option<FnVaErrorStr>,
}

impl VaApiFns {
    pub(crate) fn load() -> Result<Self, EncoderError> {
        let libva = unsafe { Library::new("libva.so.2") }
            .map_err(|e| EncoderError::LibraryNotFound(format!("libva.so.2: {e}")))?;
        let libva_drm = unsafe { Library::new("libva-drm.so.2") }
            .map_err(|e| EncoderError::LibraryNotFound(format!("libva-drm.so.2: {e}")))?;
        macro_rules! sym {
            ($lib:expr, $ty:ty, $name:literal) => {
                *$lib
                    .get::<$ty>($name)
                    .map_err(|e| EncoderError::LibraryNotFound(e.to_string()))?
            };
        }
        unsafe {
            Ok(Self {
                get_display_drm: sym!(libva_drm, FnVaGetDisplayDrm, b"vaGetDisplayDRM\0"),
                initialize: sym!(libva, FnVaInitialize, b"vaInitialize\0"),
                terminate: sym!(libva, FnVaTerminate, b"vaTerminate\0"),
                query_config_entrypoints: sym!(
                    libva,
                    FnVaQueryConfigEntrypoints,
                    b"vaQueryConfigEntrypoints\0"
                ),
                max_num_entrypoints: sym!(libva, FnVaMaxNumEntrypoints, b"vaMaxNumEntrypoints\0"),
                get_config_attributes: sym!(
                    libva,
                    FnVaGetConfigAttributes,
                    b"vaGetConfigAttributes\0"
                ),
                create_config: sym!(libva, FnVaCreateConfig, b"vaCreateConfig\0"),
                destroy_config: sym!(libva, FnVaDestroyConfig, b"vaDestroyConfig\0"),
                create_surfaces: sym!(libva, FnVaCreateSurfaces, b"vaCreateSurfaces\0"),
                destroy_surfaces: sym!(libva, FnVaDestroySurfaces, b"vaDestroySurfaces\0"),
                create_context: sym!(libva, FnVaCreateContext, b"vaCreateContext\0"),
                destroy_context: sym!(libva, FnVaDestroyContext, b"vaDestroyContext\0"),
                create_buffer: sym!(libva, FnVaCreateBuffer, b"vaCreateBuffer\0"),
                destroy_buffer: sym!(libva, FnVaDestroyBuffer, b"vaDestroyBuffer\0"),
                map_buffer: sym!(libva, FnVaMapBuffer, b"vaMapBuffer\0"),
                unmap_buffer: sym!(libva, FnVaUnmapBuffer, b"vaUnmapBuffer\0"),
                derive_image: sym!(libva, FnVaDeriveImage, b"vaDeriveImage\0"),
                create_image: sym!(libva, FnVaCreateImage, b"vaCreateImage\0"),
                put_image: sym!(libva, FnVaPutImage, b"vaPutImage\0"),
                destroy_image: sym!(libva, FnVaDestroyImage, b"vaDestroyImage\0"),
                begin_picture: sym!(libva, FnVaBeginPicture, b"vaBeginPicture\0"),
                render_picture: sym!(libva, FnVaRenderPicture, b"vaRenderPicture\0"),
                end_picture: sym!(libva, FnVaEndPicture, b"vaEndPicture\0"),
                sync_surface: sym!(libva, FnVaSyncSurface, b"vaSyncSurface\0"),
                error_str: libva.get::<FnVaErrorStr>(b"vaErrorStr\0").ok().map(|f| *f),
                _libva: libva,
                _libva_drm: libva_drm,
            })
        }
    }

    pub(crate) fn status_string(&self, st: VaStatus) -> String {
        if let Some(f) = self.error_str {
            let p = unsafe { f(st) };
            if !p.is_null()
                && let Ok(s) = unsafe { CStr::from_ptr(p) }.to_str()
            {
                return format!("{s} ({st})");
            }
        }
        format!("VAStatus({st})")
    }
}

pub(crate) struct VaBufferList<'a> {
    fns: &'a VaApiFns,
    display: VaDisplay,
    ids: Vec<VaBufferId>,
}

impl<'a> VaBufferList<'a> {
    pub(crate) fn new(fns: &'a VaApiFns, display: VaDisplay, cap: usize) -> Self {
        Self {
            fns,
            display,
            ids: Vec::with_capacity(cap),
        }
    }

    pub(crate) fn push(&mut self, id: VaBufferId) {
        self.ids.push(id);
    }

    pub(crate) fn as_mut_ptr(&mut self) -> *mut VaBufferId {
        self.ids.as_mut_ptr()
    }

    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }
}

impl Drop for VaBufferList<'_> {
    fn drop(&mut self) {
        for id in self.ids.drain(..) {
            if id != VA_INVALID_ID {
                unsafe { (self.fns.destroy_buffer)(self.display, id) };
            }
        }
    }
}

pub(crate) struct VaPictureGuard<'a> {
    fns: &'a VaApiFns,
    display: VaDisplay,
    context_id: VaContextId,
    active: bool,
}

impl<'a> VaPictureGuard<'a> {
    pub(crate) fn begin(
        fns: &'a VaApiFns,
        display: VaDisplay,
        context_id: VaContextId,
        surface: VaSurfaceId,
    ) -> Result<Self, EncoderError> {
        let st = unsafe { (fns.begin_picture)(display, context_id, surface) };
        if st != VA_STATUS_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "vaBeginPicture failed: {}",
                fns.status_string(st)
            )));
        }
        Ok(Self {
            fns,
            display,
            context_id,
            active: true,
        })
    }

    pub(crate) fn end(mut self) -> Result<(), EncoderError> {
        self.active = false;
        let st = unsafe { (self.fns.end_picture)(self.display, self.context_id) };
        if st != VA_STATUS_SUCCESS {
            return Err(EncoderError::EncodeFailed(format!(
                "vaEndPicture failed: {}",
                self.fns.status_string(st)
            )));
        }
        Ok(())
    }
}

impl Drop for VaPictureGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                let _ = (self.fns.end_picture)(self.display, self.context_id);
            }
            self.active = false;
        }
    }
}

pub(crate) fn open_va_encode_display(
    fns: &VaApiFns,
    codec: VideoCodec,
) -> Result<(File, VaDisplay, c_int, c_int), EncoderError> {
    let profiles: &[c_int] = match codec {
        VideoCodec::H264 => &[VA_PROFILE_H264_HIGH, VA_PROFILE_H264_MAIN],
        VideoCodec::Hevc => &[VA_PROFILE_HEVC_MAIN],
        VideoCodec::LosslessZstd => {
            return Err(EncoderError::InvalidConfig(
                "VA-API does not encode LosslessZstd".to_string(),
            ));
        }
    };

    for idx in 128..136u32 {
        let path = format!("/dev/dri/renderD{idx}");
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        let dpy = unsafe { (fns.get_display_drm)(file.as_raw_fd()) };
        if dpy.is_null() {
            continue;
        }
        let (mut major, mut minor) = (0, 0);
        if unsafe { (fns.initialize)(dpy, &mut major, &mut minor) } != VA_STATUS_SUCCESS {
            unsafe { (fns.terminate)(dpy) };
            continue;
        }
        let max_ep = unsafe { (fns.max_num_entrypoints)(dpy) }.max(1) as usize;
        let mut eps = vec![0 as c_int; max_ep];
        for &profile in profiles {
            let mut count = 0;
            let qst = unsafe {
                (fns.query_config_entrypoints)(dpy, profile, eps.as_mut_ptr(), &mut count)
            };
            if qst != VA_STATUS_SUCCESS || count <= 0 {
                continue;
            }
            let slice = &eps[..(count as usize).min(max_ep)];
            let chosen = if slice.contains(&VA_ENTRYPOINT_ENC_SLICE_LP) {
                Some(VA_ENTRYPOINT_ENC_SLICE_LP)
            } else if slice.contains(&VA_ENTRYPOINT_ENC_SLICE) {
                Some(VA_ENTRYPOINT_ENC_SLICE)
            } else {
                None
            };
            if let Some(ep) = chosen {
                return Ok((file, dpy, profile, ep));
            }
        }
        unsafe { (fns.terminate)(dpy) };
    }

    Err(EncoderError::UnsupportedDevice(
        "no DRM render node with VA-API hardware video encode support found".to_string(),
    ))
}
