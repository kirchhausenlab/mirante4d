#![allow(unsafe_code)]

use std::ffi::{c_char, c_int, c_uint, c_void};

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
pub const VA_ENC_MISC_PARAMETER_TYPE_FRAMERATE: c_int = 3;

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
    pub va_reserved: [usize; 4],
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
    pub va_reserved: [c_uint; 8],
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
    pub va_reserved: [c_uint; 8],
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
    pub va_reserved: [c_uint; 8],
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
    pub va_reserved: [c_uint; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VaEncMiscFrameRate {
    pub misc_type: c_int,
    pub framerate: c_uint,
    pub framerate_flags: c_uint,
    pub va_reserved: [c_uint; 2],
}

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
