//! Who may use the pipe: it is named after the user's SID, only that user (and SYSTEM) can open it, and the
//! host talks only to a pipe server running as the same user. Another local user can't read the requests
//! (cookies) or pose as the app.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

fn io_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// The TOKEN_USER of a process (8-byte aligned buffer; the SID lives inside it).
struct User(Vec<u64>);

impl User {
    fn of(process: HANDLE) -> io::Result<User> {
        // SAFETY: plain Win32 calls; the buffer is sized by the first call and outlives every pointer into it.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(io_err)?;
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            let r = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len);
            let _ = CloseHandle(token);
            r.map_err(io_err)?;
            Ok(User(buf))
        }
    }

    fn me() -> io::Result<User> {
        // SAFETY: the pseudo handle needs no closing.
        User::of(unsafe { GetCurrentProcess() })
    }

    fn sid(&self) -> PSID {
        // SAFETY: the buffer holds a TOKEN_USER filled by GetTokenInformation.
        unsafe { (*(self.0.as_ptr() as *const TOKEN_USER)).User.Sid }
    }

    fn sid_string(&self) -> io::Result<String> {
        // SAFETY: ConvertSidToStringSidW allocates with LocalAlloc; freed right after copying.
        unsafe {
            let mut s = PWSTR::null();
            ConvertSidToStringSidW(self.sid(), &mut s).map_err(io_err)?;
            let out = s.to_string().map_err(io::Error::other);
            LocalFree(Some(HLOCAL(s.0.cast())));
            out
        }
    }
}

/// The current user's SID, e.g. `S-1-5-21-…-1001`.
pub fn current_user_sid() -> io::Result<String> {
    User::me()?.sid_string()
}

/// Security attributes for a pipe that only `sid` and SYSTEM can open.
pub struct OwnerOnly(SECURITY_ATTRIBUTES);

// SAFETY: the descriptor is read-only memory owned by this value until drop.
unsafe impl Send for OwnerOnly {}
unsafe impl Sync for OwnerOnly {}

impl OwnerOnly {
    pub fn new(sid: &str) -> io::Result<OwnerOnly> {
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)").encode_utf16().chain([0]).collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: sddl is NUL-terminated; sd is freed in drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut sd, None)
        }
        .map_err(io_err)?;
        Ok(OwnerOnly(SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        }))
    }

    /// For tokio's `create_with_security_attributes_raw`.
    pub fn as_ptr(&self) -> *mut c_void {
        (&self.0 as *const SECURITY_ATTRIBUTES).cast_mut().cast()
    }
}

impl Drop for OwnerOnly {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(Some(HLOCAL(self.0.lpSecurityDescriptor))) };
    }
}

/// True when the process on the server end of `pipe` runs as the current user.
pub fn server_is_same_user(pipe: &impl AsRawHandle) -> io::Result<bool> {
    // SAFETY: pid comes from the pipe; the process handle is closed before returning.
    unsafe {
        let mut pid = 0u32;
        GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut pid).map_err(io_err)?;
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(io_err)?;
        let theirs = User::of(process);
        let _ = CloseHandle(process);
        Ok(EqualSid(User::me()?.sid(), theirs?.sid()).is_ok())
    }
}
