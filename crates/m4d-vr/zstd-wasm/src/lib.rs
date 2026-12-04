#![deny(unsafe_code)]

use ruzstd::StreamingDecoder;
use ruzstd::io_nostd::Read;
use std::alloc::{Layout, alloc as std_alloc, dealloc as std_dealloc};

#[unsafe(no_mangle)]
#[allow(unsafe_code)]
pub extern "C" fn alloc(size: usize) -> *mut u8 {
    let layout = match Layout::from_size_align(size.max(1), 8) {
        Ok(l) => l,
        Err(_) => return std::ptr::null_mut(),
    };
    unsafe { std_alloc(layout) }
}

#[unsafe(no_mangle)]
#[allow(unsafe_code)]
pub extern "C" fn dealloc(ptr: *mut u8, size: usize) {
    if ptr.is_null() {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(size.max(1), 8) {
        unsafe { std_dealloc(ptr, layout) };
    }
}

#[unsafe(no_mangle)]
#[allow(unsafe_code)]
pub extern "C" fn decompress(
    src_ptr: *const u8,
    src_len: usize,
    dst_ptr: *mut u8,
    dst_cap: usize,
) -> i32 {
    if src_ptr.is_null() || dst_ptr.is_null() || src_len == 0 || dst_cap == 0 {
        return -1;
    }
    let src = unsafe { std::slice::from_raw_parts(src_ptr, src_len) };
    let dst = unsafe { std::slice::from_raw_parts_mut(dst_ptr, dst_cap) };
    let mut decoder = match StreamingDecoder::new(src) {
        Ok(d) => d,
        Err(_) => return -2,
    };
    let mut written = 0usize;
    loop {
        if written == dst.len() {
            let mut probe = [0u8; 1];
            match decoder.read(&mut probe) {
                Ok(0) => break,
                _ => return -3,
            }
        }
        match decoder.read(&mut dst[written..]) {
            Ok(0) => break,
            Ok(n) => written += n,
            Err(_) => return -4,
        }
    }
    written as i32
}
