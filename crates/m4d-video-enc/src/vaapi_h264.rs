use crate::{
    VUI_COLOUR_PRIMARIES_BT709, VUI_MATRIX_BT709, VUI_TRANSFER_BT709, VUI_VIDEO_FULL_RANGE_FLAG,
};
use std::ffi::c_int;

pub(crate) const H264_MAX_FRAME_NUM: u32 = 16;
pub(crate) const H264_POC_LSB_MASK: u16 = 0x000F;
pub(crate) const H264_MAX_GOP_PICS: u32 = (i32::MAX as u32 / 2) - 1;

pub(crate) struct H264PictureParams {
    pub is_idr: bool,
    pub frame_num: u16,
    pub poc: c_int,
    pub pic_order_cnt_lsb: u16,
    pub idr_pic_id: u16,
    pub prev_frame_num: u16,
    pub prev_poc: c_int,
}

pub(crate) struct H264GopState {
    gop_pic_idx: u32,
    prev_frame_num: u16,
    prev_poc: c_int,
    idr_pic_id: u16,
    pending_idr: bool,
}

impl H264GopState {
    pub(crate) fn new() -> Self {
        Self {
            gop_pic_idx: 0,
            prev_frame_num: 0,
            prev_poc: 0,
            idr_pic_id: 0,
            pending_idr: true,
        }
    }

    pub(crate) fn force_idr(&mut self) {
        self.pending_idr = true;
    }

    pub(crate) fn prepare_picture(&self, force_idr: bool) -> H264PictureParams {
        let is_idr = force_idr || self.pending_idr || self.gop_pic_idx >= H264_MAX_GOP_PICS;
        let pic_idx = if is_idr { 0 } else { self.gop_pic_idx };
        let frame_num = (pic_idx % H264_MAX_FRAME_NUM) as u16;
        let poc = (pic_idx * 2) as c_int;
        let pic_order_cnt_lsb = (poc as u16) & H264_POC_LSB_MASK;
        H264PictureParams {
            is_idr,
            frame_num,
            poc,
            pic_order_cnt_lsb,
            idr_pic_id: self.idr_pic_id,
            prev_frame_num: self.prev_frame_num,
            prev_poc: self.prev_poc,
        }
    }

    pub(crate) fn commit_picture(&mut self, pic: &H264PictureParams) {
        if pic.is_idr {
            self.idr_pic_id = self.idr_pic_id.wrapping_add(1);
            self.pending_idr = false;
            self.gop_pic_idx = 1;
        } else {
            self.gop_pic_idx = self.gop_pic_idx.saturating_add(1);
        }
        self.prev_frame_num = pic.frame_num;
        self.prev_poc = pic.poc;
    }
}

struct BitWriter {
    bytes: Vec<u8>,
    cur: u8,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(64),
            cur: 0,
            bits: 0,
        }
    }

    fn put_bits(&mut self, val: u32, count: u8) {
        for i in (0..count).rev() {
            self.cur = (self.cur << 1) | (((val >> i) & 1) as u8);
            self.bits += 1;
            if self.bits == 8 {
                self.bytes.push(self.cur);
                self.cur = 0;
                self.bits = 0;
            }
        }
    }

    fn put_ue(&mut self, val: u32) {
        let code = val + 1;
        let leading = 31 - code.leading_zeros();
        self.put_bits(0, leading as u8);
        self.put_bits(code, (leading + 1) as u8);
    }

    fn put_se(&mut self, val: i32) {
        let mapped = if val <= 0 {
            (-2 * val) as u32
        } else {
            (2 * val - 1) as u32
        };
        self.put_ue(mapped);
    }

    fn finish_annex_b(mut self, nal_header: u8) -> Vec<u8> {
        self.put_bits(1, 1);
        if self.bits > 0 {
            self.put_bits(0, 8 - self.bits);
        }
        let mut out = Vec::with_capacity(self.bytes.len() + 8);
        out.extend_from_slice(&[0, 0, 0, 1, nal_header]);
        let mut zeros = 0u8;
        for b in self.bytes {
            if zeros == 2 && b <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(b);
            zeros = if b == 0 { zeros.saturating_add(1) } else { 0 };
        }
        out
    }
}

pub(crate) fn build_h264_sps_nal(profile_idc: u8, width: u32, height: u32, fps: u32) -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.put_bits(u32::from(profile_idc), 8);
    bw.put_bits(0, 8);
    bw.put_bits(52, 8);
    bw.put_ue(0);
    if profile_idc == 100 {
        bw.put_ue(1);
        bw.put_ue(0);
        bw.put_ue(0);
        bw.put_bits(0, 1);
        bw.put_bits(0, 1);
    }
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_ue(1);
    bw.put_bits(0, 1);
    bw.put_ue((width / 16).saturating_sub(1));
    bw.put_ue((height / 16).saturating_sub(1));
    bw.put_bits(1, 1);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.put_bits(1, 1);
    bw.put_bits(5, 3);
    bw.put_bits(u32::from(VUI_VIDEO_FULL_RANGE_FLAG), 1);
    bw.put_bits(1, 1);
    bw.put_bits(u32::from(VUI_COLOUR_PRIMARIES_BT709), 8);
    bw.put_bits(u32::from(VUI_TRANSFER_BT709), 8);
    bw.put_bits(u32::from(VUI_MATRIX_BT709), 8);
    bw.put_bits(0, 1);
    bw.put_bits(1, 1);
    bw.put_bits(1, 32);
    bw.put_bits(fps.saturating_mul(2), 32);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.finish_annex_b(0x67)
}

pub(crate) fn build_h264_pps_nal() -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_ue(0);
    bw.put_bits(0, 1);
    bw.put_bits(0, 2);
    bw.put_se(-2);
    bw.put_se(-2);
    bw.put_se(0);
    bw.put_bits(1, 1);
    bw.put_bits(0, 1);
    bw.put_bits(0, 1);
    bw.finish_annex_b(0x68)
}
