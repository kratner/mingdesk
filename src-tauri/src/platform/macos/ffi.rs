//! The C functions MingDesk calls on the Mac, declared by hand as M0 did. Private ones (leading underscore or
//! CGS) are marked; PLAN.md §7.12 says why they're used and what happens if one goes away.

#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types)]

use core_foundation::array::CFArrayRef;
use core_foundation::data::CFDataRef;
use core_foundation::string::CFStringRef;
use std::ffi::c_void;

pub type CFTypeRef = *const c_void;
pub type AXUIElementRef = *const c_void;
pub type AXObserverRef = *const c_void;
pub type AXObserverCallback = extern "C" fn(
    observer: AXObserverRef,
    element: AXUIElementRef,
    notification: CFStringRef,
    refcon: *mut c_void,
);
pub type CGDisplayReconfigurationCallBack =
    extern "C" fn(display: CGDirectDisplayID, flags: u32, user: *mut c_void);
pub type AXError = i32;
pub type CGWindowID = u32;
pub type CGDirectDisplayID = u32;
pub type CGSConnectionID = i32;

pub const kAXErrorSuccess: AXError = 0;
/// First call of a display change, before anything has moved.
pub const kCGDisplayBeginConfigurationFlag: u32 = 1 << 0;
pub const kAXValueCGPointType: u32 = 1;
pub const kAXValueCGSizeType: u32 = 2;

/// Every window, on screen or not, except the desktop picture and icons.
pub const kCGWindowListOptionAll: u32 = 0;
/// Only windows on screen now, documented to come front to back: the one list to take stacking order from.
pub const kCGWindowListOptionOnScreenOnly: u32 = 1 << 0;
pub const kCGWindowListExcludeDesktopElements: u32 = 1 << 4;
pub const kCGNullWindowID: CGWindowID = 0;

/// NSApplicationActivationOptions.
pub const NSApplicationActivateAllWindows: usize = 1 << 0;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    pub fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    pub fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    pub fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, seconds: f32) -> AXError;
    pub fn AXValueCreate(kind: u32, value: *const c_void) -> CFTypeRef;
    pub fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> bool;
    pub fn AXObserverCreate(
        pid: i32,
        callback: AXObserverCallback,
        observer: *mut AXObserverRef,
    ) -> AXError;
    pub fn AXObserverAddNotification(
        observer: AXObserverRef,
        element: AXUIElementRef,
        notification: CFStringRef,
        refcon: *mut c_void,
    ) -> AXError;
    pub fn AXObserverGetRunLoopSource(observer: AXObserverRef) -> CFTypeRef;

    /// Private: the CGWindowID behind an Accessibility window.
    pub fn _AXUIElementGetWindow(element: AXUIElementRef, out: *mut CGWindowID) -> AXError;
    /// Private: an Accessibility element from a 20-byte token (pid, 0, "coco", element id). Reaches windows on
    /// other desktops, which an app's AXWindows leaves out.
    pub fn _AXUIElementCreateWithRemoteToken(token: CFDataRef) -> AXUIElementRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGWindowListCopyWindowInfo(option: u32, relative_to: CGWindowID) -> CFArrayRef;
    pub fn CGGetActiveDisplayList(
        max: u32,
        displays: *mut CGDirectDisplayID,
        count: *mut u32,
    ) -> i32;
    pub fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    pub fn CGDisplayIsMain(display: CGDirectDisplayID) -> u32;
    /// The display this one mirrors, or 0 if it mirrors none.
    pub fn CGDisplayMirrorsDisplay(display: CGDirectDisplayID) -> CGDirectDisplayID;
    pub fn CGDisplayRegisterReconfigurationCallback(
        callback: CGDisplayReconfigurationCallBack,
        user: *mut c_void,
    ) -> i32;

    /// Private (SkyLight, re-exported by CoreGraphics): this process's window-server connection.
    pub fn CGSMainConnectionID() -> CGSConnectionID;
    /// Private: each display's desktops, full-screen spaces and current space.
    pub fn CGSCopyManagedDisplaySpaces(connection: CGSConnectionID) -> CFArrayRef;
    /// Private: the spaces the given windows are on. Mask 7 = every kind of space.
    pub fn CGSCopySpacesForWindows(
        connection: CGSConnectionID,
        mask: i32,
        windows: CFArrayRef,
    ) -> CFArrayRef;
}

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
}

/// The display's UUID, which outlives its CGDirectDisplayID across unplugging and sleep (create rule), or null.
/// Looked up when called rather than linked: it lives in ColorSync.framework, which MingDesk mustn't depend on at
/// launch, so a Mac without it (macOS Mojave, 10.14, is the oldest supported) still starts.
pub fn display_uuid(display: CGDirectDisplayID) -> CFTypeRef {
    type Create = unsafe extern "C" fn(CGDirectDisplayID) -> CFTypeRef;
    static CREATE: std::sync::OnceLock<Option<Create>> = std::sync::OnceLock::new();
    let create = CREATE.get_or_init(|| {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        // SAFETY: dlsym with a NUL-terminated name; a non-null result is this C function.
        let f = unsafe { dlsym(RTLD_DEFAULT, c"CGDisplayCreateUUIDFromDisplayID".as_ptr()) };
        (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, Create>(f) })
    });
    // SAFETY: the function takes a display id and returns a CFUUID or null.
    create.map_or(std::ptr::null(), |f| unsafe { f(display) })
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFUUIDCreateString(allocator: CFTypeRef, uuid: CFTypeRef) -> CFStringRef;
    pub fn CFNotificationCenterGetDistributedCenter() -> *const c_void;
    pub fn CFNotificationCenterAddObserver(
        center: *const c_void,
        observer: *const c_void,
        callback: CFNotificationCallback,
        name: CFStringRef,
        object: *const c_void,
        suspension: isize,
    );
}

pub type CFNotificationCallback = extern "C" fn(
    center: *const c_void,
    observer: *mut c_void,
    name: CFStringRef,
    object: *const c_void,
    info: *const c_void,
);
pub const CFNotificationSuspensionBehaviorDeliverImmediately: isize = 4;

/// bsm/audit.h: the login session this process belongs to (ai_asid).
#[repr(C)]
#[derive(Default)]
pub struct auditinfo_addr {
    pub ai_auid: u32,
    pub ai_mask: [u32; 2],
    /// Port, type and a 16-byte address.
    pub ai_termid: [u32; 6],
    pub ai_asid: i32,
    pub ai_flags: u64,
}

unsafe extern "C" {
    pub fn getaudit_addr(info: *mut auditinfo_addr, size: i32) -> i32;
    pub fn sysctlbyname(
        name: *const std::ffi::c_char,
        old: *mut c_void,
        old_len: *mut usize,
        new: *mut c_void,
        new_len: usize,
    ) -> i32;
}
