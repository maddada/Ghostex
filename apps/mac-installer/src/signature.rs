//! Checks the unpacked app's signature before it replaces anything.
use objc2_core_foundation::{CFRetained, CFString, CFURL};
use objc2_security::{
    kSecCSCheckAllArchitectures, kSecCSCheckNestedCode, kSecCSStrictValidate, SecCSFlags,
    SecRequirement, SecStaticCode,
};
use std::{path::Path, ptr::NonNull};

/// Ghostex, signed by its developer. macOS keeps permissions for exactly this identity, so an app that passes keeps the ones an earlier Ghostex had.
const GHOSTEX: &str = "identifier \"com.madda.ghostex.host\" and anchor apple generic and certificate leaf[subject.OU] = \"KTKP595G3B\"";

pub fn check(app: &Path) -> Result<(), String> {
    let url = CFURL::from_directory_path(app).ok_or("the app's path is not a file URL")?;

    let mut code: *const SecStaticCode = std::ptr::null();
    let status =
        unsafe { SecStaticCode::create_with_path(&url, SecCSFlags(0), NonNull::from(&mut code)) };
    let code = created(status, code.cast_mut(), "SecStaticCodeCreateWithPath")?;

    let mut requirement: *mut SecRequirement = std::ptr::null_mut();
    let status = unsafe {
        SecRequirement::create_with_string(
            &CFString::from_static_str(GHOSTEX),
            SecCSFlags(0),
            NonNull::from(&mut requirement),
        )
    };
    let requirement = created(status, requirement, "SecRequirementCreateWithString")?;

    let flags =
        SecCSFlags(kSecCSCheckAllArchitectures | kSecCSCheckNestedCode | kSecCSStrictValidate);
    match unsafe { code.check_validity(flags, Some(&requirement)) } {
        0 => Ok(()),
        status => Err(format!("SecStaticCodeCheckValidity returned {status}")),
    }
}

/// Takes over the reference a Security "Create" call returned.
fn created<T: objc2_core_foundation::Type>(
    status: i32,
    object: *mut T,
    call: &str,
) -> Result<CFRetained<T>, String> {
    match NonNull::new(object) {
        Some(object) if status == 0 => Ok(unsafe { CFRetained::from_raw(object) }),
        _ => Err(format!("{call} returned {status}")),
    }
}
