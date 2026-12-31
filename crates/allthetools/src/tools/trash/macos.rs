//! The host file of `att trash` on macOS: trashItemAtURL of NSFileManager,
//! which the Finder uses too. The Finder can then put the file back.
//!
//! Foundation has no C interface for this call, so the tool sends the
//! Objective-C messages through objc_msgSend. A CFURL is the same object as
//! an NSURL, so Core Foundation makes the URL.

use std::path::Path;

use anyhow::{Result, bail};
use core_foundation::base::TCFType;
use core_foundation::url::CFURL;

use crate::objc::{Id, Sel, class, in_pool, objc_msgSend, object, sel, text};

pub fn trash(path: &Path) -> Result<()> {
    let is_dir = std::fs::symlink_metadata(path)?.is_dir();
    let Some(url) = CFURL::from_path(path, is_dir) else {
        bail!("{} has no URL", path.display());
    };
    in_pool(|| {
        let manager = object(class(c"NSFileManager"), c"defaultManager");
        let mut error: Id = std::ptr::null_mut();
        // SAFETY: objc_msgSend is called through the type of this method,
        // which takes two NSURL and a pointer to an NSError, and gives a BOOL.
        #[allow(unsafe_code)]
        let done = unsafe {
            let send: unsafe extern "C" fn(Id, Sel, Id, *mut Id, *mut Id) -> u8 =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            send(
                manager,
                sel(c"trashItemAtURL:resultingItemURL:error:"),
                url.as_concrete_TypeRef() as Id,
                std::ptr::null_mut(),
                &mut error,
            )
        };
        if done == 0 {
            let reason = text(object(error, c"localizedDescription"));
            bail!(reason.unwrap_or_else(|| "the Finder refused it".to_owned()));
        }
        Ok(())
    })
}
