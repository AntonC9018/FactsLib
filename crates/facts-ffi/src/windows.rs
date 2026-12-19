//! Keeps the library in the process once it is loaded. `build.rs` says why, and does it on Linux.

use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

const DLL_PROCESS_ATTACH: u32 = 1;
const GET_MODULE_HANDLE_EX_FLAG_PIN: u32 = 1;
const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 4;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut *mut c_void) -> c_int;
}

/// Windows calls this when it loads the library, and gives up loading if the result is 0.
#[unsafe(no_mangle)]
extern "system" fn DllMain(module: *const c_void, reason: u32, _reserved: *const c_void) -> c_int {
    if reason != DLL_PROCESS_ATTACH {
        return 1;
    }
    let mut pinned = null_mut();
    // SAFETY: the handle of a module is an address in it, and `pinned` has room for a handle.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            module,
            &raw mut pinned,
        )
    }
}
