//! The parts of the Objective-C runtime that more than one tool needs.
//!
//! Some frameworks of macOS have no C interface. A tool then sends the
//! Objective-C messages through `objc_msgSend`.

use std::ffi::{CStr, c_char, c_void};

pub type Id = *mut c_void;
pub type Sel = *mut c_void;

#[allow(unsafe_code)]
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    /// The caller changes the type of this to the type of the method.
    pub fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

// The link loads Foundation, which registers classes such as NSFileManager.
#[allow(unsafe_code)]
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

/// The class with this name, or nil. The framework of the class must be
/// loaded.
pub fn class(name: &CStr) -> Id {
    // SAFETY: objc_getClass takes a C string, and gives nil for no class.
    #[allow(unsafe_code)]
    unsafe {
        objc_getClass(name.as_ptr())
    }
}

pub fn sel(name: &CStr) -> Sel {
    // SAFETY: the name is a C string. The runtime keeps each selector.
    #[allow(unsafe_code)]
    unsafe {
        sel_registerName(name.as_ptr())
    }
}

/// Do the work in an autorelease pool. The pool frees each object that the
/// messages give back, so the result must not hold one.
pub fn in_pool<T>(work: impl FnOnce() -> T) -> T {
    // SAFETY: the call takes nothing.
    #[allow(unsafe_code)]
    let pool = unsafe { objc_autoreleasePoolPush() };
    let result = work();
    // SAFETY: the pool came from objc_autoreleasePoolPush.
    #[allow(unsafe_code)]
    unsafe {
        objc_autoreleasePoolPop(pool)
    };
    result
}

/// Send a message that takes no argument and gives an object.
pub fn object(receiver: Id, name: &CStr) -> Id {
    if receiver.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: objc_msgSend takes the types of the method that it calls.
    // Each method sent here takes no argument and gives an object.
    #[allow(unsafe_code)]
    unsafe {
        let send: extern "C" fn(Id, Sel) -> Id =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        send(receiver, sel(name))
    }
}

/// The text of an NSString, or `None` for nil.
pub fn text(string: Id) -> Option<String> {
    if string.is_null() {
        return None;
    }
    // SAFETY: UTF8String gives a C string that lives as long as the pool.
    #[allow(unsafe_code)]
    unsafe {
        let send: extern "C" fn(Id, Sel) -> *const c_char =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let pointer = send(string, sel(c"UTF8String"));
        if pointer.is_null() {
            return None;
        }
        Some(CStr::from_ptr(pointer).to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_gives_an_object_and_its_text() {
        let name = in_pool(|| text(object(class(c"NSObject"), c"description")));
        assert_eq!(name.as_deref(), Some("NSObject"));
    }

    #[test]
    fn a_message_to_nil_gives_nil() {
        let nil = object(class(c"NoClassHasThisName"), c"description");
        assert!(nil.is_null());
        assert_eq!(text(nil), None);
    }
}
