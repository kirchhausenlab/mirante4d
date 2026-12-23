#![allow(unsafe_code)]

use crate::UserEvent;
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, msg_send, sel};
use std::ffi::{CStr, OsStr, c_char};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;
use std::sync::Mutex;
use winit::event_loop::EventLoopProxy;

static OPEN_URL_PROXY: Mutex<Option<EventLoopProxy<UserEvent>>> = Mutex::new(None);

pub(crate) fn install_open_url_handler(proxy: EventLoopProxy<UserEvent>) {
    *OPEN_URL_PROXY.lock().unwrap_or_else(|e| e.into_inner()) = Some(proxy);
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let delegate: *mut AnyObject = msg_send![app, delegate];
        let Some(retained_delegate) = Retained::<AnyObject>::retain(delegate) else {
            return;
        };
        let cls = retained_delegate.class() as *const AnyClass as *mut AnyClass;
        let imp = std::mem::transmute::<
            unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject),
            Imp,
        >(application_open_urls);
        let added = class_addMethod(cls, sel!(application:openURLs:), imp, c"v@:@@".as_ptr());
        if !added.as_bool() {
            eprintln!("Warning: failed to install application:openURLs: handler");
        }
        let nil: *mut AnyObject = ptr::null_mut();
        let delegate_ptr = Retained::as_ptr(&retained_delegate) as *mut AnyObject;
        let _: () = msg_send![app, setDelegate: nil];
        let _: () = msg_send![app, setDelegate: delegate_ptr];
    }
}

unsafe extern "C-unwind" fn application_open_urls(
    _this: *mut AnyObject,
    _cmd: Sel,
    _app: *mut AnyObject,
    urls: *mut AnyObject,
) {
    if urls.is_null() {
        return;
    }
    let Some(proxy) = OPEN_URL_PROXY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    else {
        return;
    };
    let count: usize = unsafe { msg_send![urls, count] };
    for i in 0..count {
        let url: *mut AnyObject = unsafe { msg_send![urls, objectAtIndex: i] };
        if url.is_null() {
            continue;
        }
        let is_file: Bool = unsafe { msg_send![url, isFileURL] };
        if !is_file.as_bool() {
            continue;
        }
        let path_ns: *mut AnyObject = unsafe { msg_send![url, path] };
        if path_ns.is_null() {
            continue;
        }
        let cstr: *const c_char = unsafe { msg_send![path_ns, UTF8String] };
        if cstr.is_null() {
            continue;
        }
        let bytes = unsafe { CStr::from_ptr(cstr) }.to_bytes();
        if bytes.is_empty() {
            continue;
        }
        let path = PathBuf::from(OsStr::from_bytes(bytes));
        let _ = proxy.send_event(UserEvent::OpenPackage(path));
    }
}
