//! Windows: permissions are ACLs, set with the `windows` crate (advapi32).

use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW, SetSecurityInfo,
    TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows::Win32::Security::{
    ACL, CopySid, CreateWellKnownSid, DACL_SECURITY_INFORMATION, GetLengthSid, GetTokenInformation,
    NO_INHERITANCE, PROTECTED_DACL_SECURITY_INFORMATION, PSID, SECURITY_MAX_SID_SIZE, TOKEN_QUERY,
    TOKEN_USER, TokenUser, WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows::Win32::Storage::FileSystem::{FILE_ALL_ACCESS, WRITE_DAC};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::PWSTR;

use crate::common::replace_file;

pub(crate) const HOME_VAR: &str = "USERPROFILE";

const GENERIC_WRITE: u32 = 0x4000_0000;

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    // The folder keeps the ACL it inherits: under the user's profile that is already private.
    fs::create_dir_all(path)
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_file(path, bytes, |tmp| {
        // Nobody else may open the file while it exists under this name (share mode 0), and its
        // ACL is replaced through this handle before the first byte is written.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .access_mode(GENERIC_WRITE | WRITE_DAC.0)
            .share_mode(0)
            .open(tmp)?;
        set_private_dacl(HANDLE(file.as_raw_handle()))?;
        Ok(file)
    })
}

/// A SID in a buffer this struct owns (u64 so it is aligned like the OS expects).
pub(crate) struct Sid(Vec<u64>);

impl Sid {
    pub(crate) fn psid(&self) -> PSID {
        PSID(self.0.as_ptr() as *mut _)
    }
}

fn sid_buffer(bytes: u32) -> Vec<u64> {
    vec![0u64; (bytes as usize).div_ceil(8)]
}

pub(crate) fn well_known_sid(kind: WELL_KNOWN_SID_TYPE) -> io::Result<Sid> {
    let mut size = SECURITY_MAX_SID_SIZE;
    let mut buf = sid_buffer(size);
    // SAFETY: the buffer holds `size` bytes.
    unsafe { CreateWellKnownSid(kind, None, Some(PSID(buf.as_mut_ptr().cast())), &mut size)? };
    Ok(Sid(buf))
}

pub(crate) fn current_user_sid() -> io::Result<Sid> {
    let mut token = HANDLE::default();
    // SAFETY: GetCurrentProcess returns a pseudo handle; `token` receives a handle we close below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
    let result = (|| {
        let mut len = 0u32;
        // SAFETY: asks only for the size; the expected "buffer too small" error is ignored.
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut len) };
        let mut buf = sid_buffer(len);
        // SAFETY: the buffer holds `len` bytes.
        unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                len,
                &mut len,
            )?
        };
        // SAFETY: on success the buffer starts with a TOKEN_USER whose SID points into it.
        let user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
        let sid_len = unsafe { GetLengthSid(user.User.Sid) };
        let mut out = sid_buffer(sid_len);
        // SAFETY: `out` holds `sid_len` bytes; the source SID lives in `buf`.
        unsafe { CopySid(sid_len, PSID(out.as_mut_ptr().cast()), user.User.Sid)? };
        Ok(Sid(out))
    })();
    // SAFETY: `token` was opened above.
    let _ = unsafe { CloseHandle(token) };
    result
}

/// The three SIDs a private file grants: the current user, SYSTEM, Administrators.
pub(crate) fn private_sids() -> io::Result<[Sid; 3]> {
    Ok([
        current_user_sid()?,
        well_known_sid(WinLocalSystemSid)?,
        well_known_sid(WinBuiltinAdministratorsSid)?,
    ])
}

fn full_control(sid: &Sid) -> EXPLICIT_ACCESS_W {
    EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS.0,
        grfAccessMode: SET_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: PWSTR(sid.psid().0.cast()),
            ..Default::default()
        },
    }
}

/// Replaces the file's DACL with full control for the three SIDs and turns off inheritance.
fn set_private_dacl(handle: HANDLE) -> io::Result<()> {
    let sids = private_sids()?;
    let entries = sids.each_ref().map(full_control);
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: `entries` point at SIDs that live until the end of this function; `acl` receives a
    // LocalAlloc'ed ACL freed below.
    let err = unsafe { SetEntriesInAclW(Some(&entries), None, &mut acl) };
    if err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(err.0 as i32));
    }
    // SAFETY: `handle` is open with WRITE_DAC; `acl` is valid.
    let err = unsafe {
        SetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(acl),
            None,
        )
    };
    // SAFETY: allocated by SetEntriesInAclW.
    unsafe { LocalFree(Some(HLOCAL(acl.cast()))) };
    if err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(err.0 as i32));
    }
    Ok(())
}

pub(crate) fn wait_for_shutdown() -> crate::ShutdownFuture {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close};
    // Listen now, not when the future is first polled: an event in between would end the
    // process without a clean stop.
    let events = ctrl_c().and_then(|c| Ok((c, ctrl_break()?, ctrl_close()?)));
    Box::pin(async move {
        let (mut c, mut brk, mut close) = events?;
        tokio::select! {
            _ = c.recv() => {}
            _ = brk.recv() => {}
            _ = close.recv() => {}
        }
        Ok(())
    })
}

/// Reading a file's ACL back, for tests here and in other crates.
#[cfg(any(test, feature = "fake"))]
pub(crate) mod check {
    use super::*;
    use windows::Win32::Security::Authorization::GetNamedSecurityInfoW;
    use windows::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, EqualSid, GetAce, GetSecurityDescriptorControl,
        INHERITED_ACE, PSECURITY_DESCRIPTOR, SE_DACL_PROTECTED,
    };
    use windows::core::HSTRING;

    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

    /// One ACE: (allowed, inherited, mask, which of `private_sids`).
    pub(crate) type Ace = (bool, bool, u32, Option<usize>);

    /// Whether inheritance is off, and every ACE.
    pub(crate) fn read_acl(path: &Path) -> io::Result<(bool, Vec<Ace>)> {
        let expected = private_sids()?;
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: on success `sd` is LocalAlloc'ed (freed below) and `dacl` points into it.
        let err = unsafe {
            GetNamedSecurityInfoW(
                &HSTRING::from(path.as_os_str()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut dacl),
                None,
                &mut sd,
            )
        };
        if err != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(err.0 as i32));
        }
        let result = (|| {
            let mut control = 0u16;
            let mut revision = 0u32;
            unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut revision)? };
            let protected = control & SE_DACL_PROTECTED.0 != 0;
            let mut aces = Vec::new();
            let count = if dacl.is_null() {
                0
            } else {
                unsafe { (*dacl).AceCount }
            };
            for i in 0..count {
                let mut ace: *mut core::ffi::c_void = ptr::null_mut();
                unsafe { GetAce(dacl, i as u32, &mut ace)? };
                let header = unsafe { &*(ace as *const ACE_HEADER) };
                let allowed = header.AceType == ACCESS_ALLOWED_ACE_TYPE;
                let inherited = header.AceFlags & INHERITED_ACE.0 as u8 != 0;
                let (mask, which) = if allowed {
                    let a = unsafe { &*(ace as *const ACCESS_ALLOWED_ACE) };
                    let sid = PSID((&a.SidStart as *const u32) as *mut _);
                    let which = expected
                        .iter()
                        .position(|e| unsafe { EqualSid(e.psid(), sid) }.is_ok());
                    (a.Mask, which)
                } else {
                    (0, None)
                };
                aces.push((allowed, inherited, mask, which));
            }
            Ok((protected, aces))
        })();
        unsafe { LocalFree(Some(HLOCAL(sd.0))) };
        result
    }

    /// `None` when the file is exactly as `write_private_file` leaves it, otherwise what differs.
    pub(crate) fn private_file_problem(path: &Path) -> io::Result<Option<String>> {
        let (protected, mut aces) = read_acl(path)?;
        aces.sort_by_key(|a| a.3);
        let want: Vec<Ace> = (0..3)
            .map(|i| (true, false, FILE_ALL_ACCESS.0, Some(i)))
            .collect();
        Ok(if protected && aces == want {
            None
        } else {
            Some(format!("protected: {protected}, ACEs: {aces:?}"))
        })
    }

    pub(crate) fn private_dir_problem(_path: &Path) -> io::Result<Option<String>> {
        // Folders keep their inherited ACL on Windows.
        Ok(None)
    }

    pub(crate) fn interrupt(_pid: u32) -> io::Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::check::{private_file_problem, read_acl};
    use super::*;
    use crate::common::tmp_leftovers;

    fn assert_private(path: &Path) {
        assert_eq!(private_file_problem(path).unwrap(), None);
    }

    #[test]
    fn file_acl_is_user_system_admins_only() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        write_private_file(&f, b"secret").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"secret");
        assert_private(&f);
    }

    #[test]
    fn a_plain_file_is_not_private() {
        // Guards the check above: a file created normally inherits its folder's ACL.
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("plain");
        fs::write(&f, b"x").unwrap();
        let (protected, aces) = read_acl(&f).unwrap();
        assert!(private_file_problem(&f).unwrap().is_some());
        assert!(!protected);
        assert!(aces.iter().any(|a| a.1), "{aces:?}");
    }

    #[test]
    fn overwriting_keeps_the_acl() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        fs::write(&f, b"old").unwrap();
        write_private_file(&f, b"new").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"new");
        assert_private(&f);
        write_private_file(&f, b"newer").unwrap();
        assert_private(&f);
        assert!(tmp_leftovers(dir.path()).is_empty());
    }

    #[test]
    fn dir_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("a").join("data");
        create_private_dir(&sub).unwrap();
        assert!(sub.is_dir());
        create_private_dir(&sub).unwrap();
    }
}
