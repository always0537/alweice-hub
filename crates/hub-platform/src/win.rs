//! Windows: permissions are ACLs, set with the `windows` crate (advapi32).

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GetSecurityInfo, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW,
    SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows::Win32::Security::{
    ACE_FLAGS, ACL, CONTAINER_INHERIT_ACE, CopySid, CreateWellKnownSid, DACL_SECURITY_INFORMATION,
    EqualSid, GetLengthSid, GetTokenInformation, NO_INHERITANCE, OBJECT_INHERIT_ACE,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser, WELL_KNOWN_SID_TYPE,
    WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAGS_AND_ATTRIBUTES, FILE_WRITE_ATTRIBUTES,
    GetVolumePathNameW, MOVE_FILE_FLAGS, MoveFileExW, READ_CONTROL, SetFileAttributesW, WRITE_DAC,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, OpenProcessToken, OpenThread,
    ResumeThread, THREAD_SUSPEND_RESUME,
};
use windows::core::{PCWSTR, PWSTR};

use crate::common::replace_file;
use crate::paths::Style;

pub(crate) const HOME_VAR: &str = "USERPROFILE";

pub(crate) const PATH_STYLE: Style = Style::Windows;

/// `FILE_ATTRIBUTE_HIDDEN`.
const HIDDEN: u32 = 0x2;

pub(crate) fn has_hidden_attribute(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & HIDDEN != 0
}

/// The drives that exist, `C:\` style.
pub(crate) fn fs_roots() -> Vec<PathBuf> {
    (b'A'..=b'Z')
        .map(|d| PathBuf::from(format!("{}:\\", d as char)))
        .filter(|p| p.is_dir())
        .collect()
}

/// See `crate::release_asset_name`.
pub(crate) fn release_asset_name() -> Option<&'static str> {
    if cfg!(target_arch = "x86_64") {
        Some("alweice-hub-x86_64-pc-windows-msvc.exe")
    } else {
        None
    }
}

/// Windows has no execute bit: nothing to do.
pub(crate) fn make_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// `ERROR_SHARING_VIOLATION`.
pub(crate) fn is_file_in_use(error: &io::Error) -> bool {
    error.raw_os_error() == Some(32)
}

/// See `crate::unix_mode`.
pub(crate) fn unix_mode(_meta: &fs::Metadata) -> Option<u32> {
    None
}

/// See `crate::copy_link`. A junction reads as a folder link here, so it is copied as one.
pub(crate) fn copy_link(link: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
    let is_dir = fs::symlink_metadata(link)?.file_type().is_symlink_dir();
    let target = fs::read_link(link)?;
    if is_dir {
        symlink_dir(&target, to)
    } else {
        symlink_file(&target, to)
    }
}

/// Windows has no permission bits: nothing to do.
pub(crate) fn set_unix_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// Windows has no permission bits: the file is made as any other.
pub(crate) fn create_new_with_mode(path: &Path, _mode: u32) -> io::Result<fs::File> {
    fs::File::create_new(path)
}

/// See `crate::set_modified`. `std::fs::File`'s own ways to open ask for no
/// `FILE_WRITE_ATTRIBUTES`, and a folder opens only with `FILE_FLAG_BACKUP_SEMANTICS`.
pub(crate) fn set_modified(path: &Path, time: std::time::SystemTime) -> io::Result<()> {
    OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?
        .set_modified(time)
}

/// `ERROR_PRIVILEGE_NOT_HELD`: making a symbolic link without Developer Mode or an administrator.
const PRIVILEGE_NOT_HELD: i32 = 1314;

/// See `crate::make_link`.
pub(crate) fn make_link(target: &str, at: &Path) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let target = Path::new(target);
    let resolved = match at.parent() {
        Some(folder) if target.is_relative() => folder.join(target),
        _ => target.to_path_buf(),
    };
    let made = if fs::metadata(&resolved).is_ok_and(|m| m.is_dir()) {
        symlink_dir(target, at)
    } else {
        symlink_file(target, at)
    };
    made.map_err(|e| match e.raw_os_error() {
        Some(PRIVILEGE_NOT_HELD) => io::Error::new(io::ErrorKind::Unsupported, e),
        // A folder entry (a folder or a folder link) at `at` gives access denied, not "exists".
        _ if fs::symlink_metadata(at).is_ok() => io::Error::new(io::ErrorKind::AlreadyExists, e),
        _ => e,
    })
}

/// `ERROR_FILE_EXISTS` and `ERROR_ALREADY_EXISTS`: what `MoveFileExW` gives when the name is
/// taken by a file or by a folder.
const EXISTS_CODES: [i32; 2] = [80, 183];

/// See `crate::rename_no_replace`. Without `MOVEFILE_REPLACE_EXISTING` nothing at `to` is
/// replaced; without `MOVEFILE_COPY_ALLOWED` a move to another drive fails instead of copying.
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let (w_from, w_to) = (wide_path(from), wide_path(to));
    // SAFETY: both are NUL-terminated UTF-16 strings that outlive the call.
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(w_from.as_ptr()),
            PCWSTR(w_to.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    };
    moved.map_err(|e| {
        let e = io::Error::from(e);
        match e.raw_os_error() {
            Some(code) if EXISTS_CODES.contains(&code) => {
                io::Error::new(io::ErrorKind::AlreadyExists, e)
            }
            _ => e,
        }
    })
}

/// `path` as a NUL-terminated UTF-16 string, in the `\\?\` form when it is absolute: without it
/// `MoveFileExW` stops at 260 characters (the executable does not declare `longPathAware`),
/// where the standard library, which adds the prefix itself, does not.
pub(crate) fn wide_path(path: &Path) -> Vec<u16> {
    verbatim(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// `C:\a\b` as `\\?\C:\a\b` and `\\server\share\a` as `\\?\UNC\server\share\a`, with `.`
/// and `..` resolved (a `\\?\` path takes every part literally). Anything else is returned as is.
fn verbatim(path: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    let mut parts = path.components();
    let mut out = match parts.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(d) => PathBuf::from(format!("\\\\?\\{}:\\", char::from(d))),
            Prefix::UNC(server, share) => {
                let mut s = std::ffi::OsString::from("\\\\?\\UNC\\");
                s.push(server);
                s.push("\\");
                s.push(share);
                s.push("\\");
                PathBuf::from(s)
            }
            _ => return path.to_path_buf(),
        },
        _ => return path.to_path_buf(),
    };
    if !matches!(parts.next(), Some(Component::RootDir)) {
        return path.to_path_buf();
    }
    let depth = out.components().count();
    for part in parts {
        match part {
            Component::Normal(name) => out.push(name),
            Component::ParentDir if out.components().count() > depth => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

/// What Windows uses when `PATHEXT` is not set.
const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// `<dir>\<name><ext>` for each folder of `path_env` and each `PATHEXT` extension: the first
/// that is a file. Relative folders in PATH are skipped.
pub(crate) fn find_executable(name: &str, path_env: &OsStr) -> Option<PathBuf> {
    let pathext = std::env::var("PATHEXT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_PATHEXT.to_string());
    let exts: Vec<String> = pathext
        .split(';')
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| e.starts_with('.') && e.len() > 1)
        .collect();
    std::env::split_paths(path_env)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| exts.iter().map(move |ext| dir.join(format!("{name}{ext}"))))
        .find(|p| p.is_file())
}

fn is_batch_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// The system folder's `cmd.exe`. Named in full: a bare `cmd.exe` would be looked for in this
/// program's own folder first.
pub(crate) fn system_cmd() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    // SAFETY: the buffer and its length are passed together; the result is the length written.
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])).join("cmd.exe"))
}

/// `<path> --version`. A `.cmd` or `.bat` only runs through `cmd.exe`:
/// `cmd.exe /d /c ""<path>" --version"` (cmd removes the outer pair of quotes). The path comes
/// from searching PATH, never from what a user typed, and cannot contain `"`. cmd expands
/// `%NAME%` even inside quotes and has no escape for it on its command line, so a batch file
/// whose path holds `%` is not run (its version is unknown).
pub(crate) fn version_command(path: &Path) -> Option<Command> {
    if is_batch_file(path) {
        let text = path.to_str()?;
        if text.contains('%') {
            return None;
        }
        let mut cmd = Command::new(system_cmd()?);
        cmd.raw_arg(format!("/d /c \"\"{text}\" --version\""));
        Some(cmd)
    } else {
        let mut cmd = Command::new(path);
        cmd.arg("--version");
        Some(cmd)
    }
}

/// The child starts suspended, so it can be put in the Job object before it runs anything;
/// [`ProcessGroup::attach`] then lets it run.
pub(crate) fn prepare_group(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW.0 | CREATE_SUSPENDED.0);
}

pub(crate) const HOST_OS: crate::HostOs = crate::HostOs::Windows;

/// `%SystemRoot%\System32\OpenSSH`, when it exists.
pub(crate) fn system_openssh_dir() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").filter(|v| !v.is_empty())?;
    let dir = PathBuf::from(root).join("System32").join("OpenSSH");
    dir.is_dir().then_some(dir)
}

/// Nothing to add: the Job object `prepare_group` leads to already ends the child when this
/// process ends (its last handle closes, and the Job kills everything in it).
#[cfg(feature = "process")]
pub(crate) fn tie_to_parent(_cmd: &mut Command) {}

/// Resumes every thread of process `pid` (a process started suspended has one).
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: a snapshot of all threads; the handle is closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)? };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut resumed = 0;
    // SAFETY: `entry` has its size set, as these calls require.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: the thread handle is closed right after resuming.
            if let Ok(thread) =
                unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
            {
                unsafe { ResumeThread(thread) };
                let _ = unsafe { CloseHandle(thread) };
                resumed += 1;
            }
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: opened above.
    let _ = unsafe { CloseHandle(snapshot) };
    if resumed == 0 {
        return Err(io::Error::other("no thread to resume"));
    }
    Ok(())
}

/// A Job object holding the child and everything it starts; killing it, or closing its last
/// handle, ends them all.
pub(crate) struct ProcessGroup(HANDLE);

// SAFETY: the Job handle is owned by this value and only used with TerminateJobObject and
// CloseHandle, which may be called from any thread; nothing else reads or changes it.
unsafe impl Send for ProcessGroup {}
// SAFETY: as above; `kill` takes `&self` and TerminateJobObject is safe to call concurrently.
unsafe impl Sync for ProcessGroup {}

impl ProcessGroup {
    fn new(child: &Child) -> io::Result<ProcessGroup> {
        ProcessGroup::for_handle(child.as_raw_handle())
    }

    /// A new Job object (killing everything in it when its last handle closes) with process
    /// `process` in it.
    fn for_handle(process: RawHandle) -> io::Result<ProcessGroup> {
        // SAFETY: no attributes, no name; the handle is owned by the returned value.
        let job = ProcessGroup(unsafe { CreateJobObjectW(None, PCWSTR::null())? });
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is the struct this information class expects, with its size.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?
        };
        // SAFETY: both handles are open; the caller keeps the process's open for this call.
        unsafe { AssignProcessToJobObject(job.0, HANDLE(process))? };
        Ok(job)
    }

    /// Puts the (suspended) tokio child in a new Job object, then lets it run. Unlike
    /// [`ProcessGroup::attach`], a child that cannot be put in a job is not let run: the error
    /// is returned and the caller kills it.
    #[cfg(feature = "process")]
    pub(crate) fn attach_tokio(child: &tokio::process::Child) -> io::Result<ProcessGroup> {
        let gone = || io::Error::other("the child has already exited");
        let handle = child.raw_handle().ok_or_else(gone)?;
        let pid = child.id().ok_or_else(gone)?;
        let job = ProcessGroup::for_handle(handle)?;
        resume(pid)?;
        Ok(job)
    }

    /// Puts the (suspended) child in a new Job object, then lets it run, also when the job
    /// could not be made (it then runs on its own and only it is killed at the timeout).
    pub(crate) fn attach(child: &Child) -> io::Result<ProcessGroup> {
        let job = ProcessGroup::new(child);
        resume(child.id())?;
        job
    }

    pub(crate) fn kill(&self) {
        // SAFETY: the handle is open until drop.
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}

/// Whether the child has exited. Windows keeps its process handle (and so its id) until the
/// `Child` is dropped, so asking does not free anything.
pub(crate) fn has_exited(child: &mut Child) -> io::Result<bool> {
    Ok(child.try_wait()?.is_some())
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        // SAFETY: opened in `attach`, closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

const GENERIC_WRITE: u32 = 0x4000_0000;

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    // The folder keeps the ACL it inherits: under the user's profile that is already private.
    fs::create_dir_all(path)
}

/// The attributes `SetFileAttributesW` takes: read-only, hidden, system, archive, temporary,
/// offline, not content indexed. Others it reads back (directory, reparse point) it refuses.
const SETTABLE_ATTRIBUTES: u32 = 0x1 | 0x2 | 0x4 | 0x20 | 0x100 | 0x1000 | 0x2000;

pub(crate) fn create_trash_dir(path: &Path) -> io::Result<()> {
    let existed = path.is_dir();
    fs::create_dir_all(path)?;
    // A folder cannot be opened without backup semantics. Setting inheritable ACEs reads the
    // descriptor back to pass them on, so READ_CONTROL is needed beside WRITE_DAC.
    let dir = OpenOptions::new()
        .access_mode(WRITE_DAC.0 | READ_CONTROL.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?;
    // The owner of a folder can always change its DACL back, so one another user made first
    // is refused, as Linux refuses to chmod it.
    if existed && !owner_allowed(&owner_of(HANDLE(dir.as_raw_handle()))?, &private_sids()?) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} belongs to another user", path.display()),
        ));
    }
    set_dacl(
        HANDLE(dir.as_raw_handle()),
        CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE,
    )?;
    drop(dir);
    let attributes = fs::metadata(path)?.file_attributes();
    let wide = wide_path(path);
    // SAFETY: a NUL-terminated UTF-16 string that outlives the call.
    unsafe {
        SetFileAttributesW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES((attributes & SETTABLE_ATTRIBUTES) | HIDDEN),
        )?
    };
    Ok(())
}

/// The owner SID of the item open at `handle` (with READ_CONTROL).
fn owner_of(handle: HANDLE) -> io::Result<Sid> {
    let mut owner = PSID::default();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: on success `sd` is LocalAlloc'ed (freed below) and `owner` points into it.
    let err = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut sd),
        )
    };
    if err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(err.0 as i32));
    }
    let copied = (|| {
        // SAFETY: `owner` is a valid SID inside `sd`; `out` holds `len` bytes.
        let len = unsafe { GetLengthSid(owner) };
        let mut out = sid_buffer(len);
        unsafe { CopySid(len, PSID(out.as_mut_ptr().cast()), owner)? };
        Ok(Sid(out))
    })();
    // SAFETY: allocated by GetSecurityInfo.
    unsafe { LocalFree(Some(HLOCAL(sd.0))) };
    copied
}

/// Whether `owner` is one of `allowed`.
fn owner_allowed(owner: &Sid, allowed: &[Sid]) -> bool {
    allowed
        .iter()
        // SAFETY: both are valid SIDs in buffers that outlive the call.
        .any(|a| unsafe { EqualSid(a.psid(), owner.psid()) }.is_ok())
}

/// `MAX_PATH`: `GetVolumePathNameW` wants at least this plus one, or the input's length plus one.
const MAX_PATH: usize = 260;

/// See `crate::volume_of`.
pub(crate) fn volume_of(path: &Path) -> io::Result<crate::Volume> {
    let resolved = fs::canonicalize(path)?;
    let input: Vec<u16> = resolved
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = vec![0u16; input.len().max(MAX_PATH + 1)];
    // SAFETY: `input` is NUL-terminated and `buf` is long enough, both outlive the call.
    unsafe { GetVolumePathNameW(PCWSTR(input.as_ptr()), &mut buf)? };
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let root = as_user_sees(&String::from_utf16_lossy(&buf[..len]));
    Ok(crate::Volume {
        id: root.to_lowercase(),
        root: PathBuf::from(root),
    })
}

/// `\\?\C:\x` as `C:\x` and `\\?\UNC\server\share` as `\\server\share`; anything else as is.
fn as_user_sees(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_file(path, bytes, |tmp| {
        let file = open_new_private(tmp)?;
        set_private_dacl(HANDLE(file.as_raw_handle()))?;
        Ok(file)
    })
}

/// Nobody else may open the file while this handle is open (share mode 0), so an ACL set through
/// it is there before anyone can read the first byte.
fn open_new_private(path: &Path) -> io::Result<fs::File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | WRITE_DAC.0)
        .share_mode(0)
        .open(path)
}

/// A new file with the ACL of [`write_private_file`], or with none on a drive that has no ACLs
/// (exFAT).
pub(crate) fn create_private_file(path: &Path) -> io::Result<fs::File> {
    let file = open_new_private(path)?;
    let _ = set_private_dacl(HANDLE(file.as_raw_handle()));
    Ok(file)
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

fn full_control(sid: &Sid, inheritance: ACE_FLAGS) -> EXPLICIT_ACCESS_W {
    EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS.0,
        grfAccessMode: SET_ACCESS,
        grfInheritance: inheritance,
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
    set_dacl(handle, NO_INHERITANCE)
}

/// Replaces the DACL with full control for the three SIDs, each passed on to children as
/// `inheritance` says, and stops taking ACEs from the folder above.
fn set_dacl(handle: HANDLE, inheritance: ACE_FLAGS) -> io::Result<()> {
    let sids = private_sids()?;
    let entries = sids.each_ref().map(|sid| full_control(sid, inheritance));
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
        let (protected, aces) = read_acl_flags(path)?;
        Ok((protected, aces.into_iter().map(|(ace, _)| ace).collect()))
    }

    /// [`read_acl`] with each ACE's flags (`AceFlags`).
    fn read_acl_flags(path: &Path) -> io::Result<(bool, Vec<(Ace, u8)>)> {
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
                aces.push(((allowed, inherited, mask, which), header.AceFlags));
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

    /// The ACEs `create_trash_dir` sets, each passed on to files and folders, and the hidden
    /// attribute.
    pub(crate) fn trash_dir_problem(path: &Path) -> io::Result<Option<String>> {
        let (protected, mut aces) = read_acl_flags(path)?;
        aces.sort_by_key(|a| a.0.3);
        let inherit = (CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE).0 as u8;
        let want: Vec<(Ace, u8)> = (0..3)
            .map(|i| ((true, false, FILE_ALL_ACCESS.0, Some(i)), inherit))
            .collect();
        let hidden = fs::metadata(path)?.file_attributes() & HIDDEN != 0;
        Ok(if protected && aces == want && hidden {
            None
        } else {
            Some(format!(
                "protected: {protected}, hidden: {hidden}, ACEs: {aces:?}"
            ))
        })
    }

    pub(crate) fn interrupt(_pid: u32) -> io::Result<bool> {
        Ok(false)
    }

    pub(crate) fn write_fake_cli(dir: &Path, name: &str, output: &str) -> io::Result<PathBuf> {
        let path = dir.join(format!("{name}.cmd"));
        fs::write(&path, format!("@echo off\r\necho {output}\r\n"))?;
        Ok(path)
    }

    /// See `crate::testing::write_failing_cli`. The redirection comes first: written after the
    /// text, the space before it would be printed too.
    pub(crate) fn write_failing_cli(
        dir: &Path,
        name: &str,
        stderr: &str,
        exit_code: i32,
    ) -> io::Result<PathBuf> {
        let path = dir.join(format!("{name}.cmd"));
        fs::write(
            &path,
            format!("@echo off\r\n>&2 echo {stderr}\r\nexit /b {exit_code}\r\n"),
        )?;
        Ok(path)
    }

    /// `text` as a PowerShell single-quoted string. PowerShell also takes the typographic
    /// single quotes as quotes, so those are doubled too.
    fn ps_quote(text: &str) -> String {
        let mut out = String::from("'");
        for c in text.chars() {
            if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                out.push(c);
            }
            out.push(c);
        }
        out.push('\'');
        out
    }

    /// A PowerShell expression for a reply line, its `{{key}}`s read from `$line`.
    fn ps_reply(line: &str) -> String {
        use crate::testing::Part;
        let parts: Vec<String> = crate::testing::template(line)
            .into_iter()
            .map(|part| match part {
                Part::Text(text) => ps_quote(text),
                Part::Field(key) => format!("(Get-Field $line {})", ps_quote(key)),
            })
            .collect();
        if parts.is_empty() {
            "''".to_string()
        } else {
            parts.join(" + ")
        }
    }

    /// The PowerShell lines that print `text` (an expression made from `line`) as a line to
    /// `writer`, after the files the line waits for.
    fn ps_print(
        script: &crate::testing::CliScript,
        line: &str,
        text: &str,
        writer: &str,
    ) -> io::Result<String> {
        let mut ps = String::new();
        for file in script.waits_of(line) {
            let file = file
                .to_str()
                .ok_or_else(|| io::Error::other("a file to wait for is not valid Unicode"))?;
            ps.push_str(&format!("Wait-File {}\r\n", ps_quote(file)));
        }
        ps.push_str(&format!("{writer}.WriteLine({text})\r\n"));
        Ok(ps)
    }

    /// See `crate::testing::write_recording_cli`: `name.cmd` runs `name.ps1`.
    pub(crate) fn write_recording_cli(
        dir: &Path,
        name: &str,
        script: &crate::testing::CliScript,
        wait_limit: std::time::Duration,
    ) -> io::Result<PathBuf> {
        let cli = dir.join(format!("{name}.cmd"));
        let rec = crate::testing::recording_path(&cli);
        let rec = rec
            .to_str()
            .ok_or_else(|| io::Error::other("the folder is not valid Unicode"))?;
        let mut ps = String::from(PS_PRELUDE);
        ps.push_str(&format!(
            "function Wait-File([string]$path) {{\r\n  $tries = {}\r\n  \
             while (-not (Test-Path -LiteralPath $path)) {{\r\n    \
             if ($tries -le 0) {{ exit {} }}\r\n    $tries--\r\n    \
             Start-Sleep -Milliseconds 100\r\n  }}\r\n}}\r\n",
            wait_limit.as_millis() / 100,
            crate::testing::WAIT_FAILED,
        ));
        ps.push_str(&format!("$rec = {}\r\n", ps_quote(rec)));
        ps.push_str(PS_RECORD);
        if script.grandchild {
            // Started by this process, so it is in the same Job (which allows no breakaway);
            // its output goes to a file, not to this process's stdout.
            ps.push_str(
                "$gc = Start-Process -FilePath ping -ArgumentList '-n','61','127.0.0.1' \
                 -NoNewWindow -PassThru -RedirectStandardOutput \"$rec.gc\"\r\n",
            );
            ps.push_str("[IO.File]::AppendAllText($rec, \"grandchild`0$($gc.Id)`0\", $utf8)\r\n");
        }
        for line in &script.stdout {
            ps.push_str(&ps_print(script, line, &ps_quote(line), "$out")?);
        }
        if !script.prompt.is_empty() {
            ps.push_str(&format!("$out.Write({})\r\n", ps_quote(&script.prompt)));
        }
        for line in &script.stderr {
            ps.push_str(&ps_print(script, line, &ps_quote(line), "$err")?);
        }
        ps.push_str("while ($null -ne ($line = $in.ReadLine())) {\r\n");
        ps.push_str("  [IO.File]::AppendAllText($rec, \"stdin`0$line`0\", $utf8)\r\n");
        for (rules, writer) in [(&script.replies, "$out"), (&script.err_replies, "$err")] {
            for (i, (needle, lines)) in rules.iter().enumerate() {
                let keyword = if i == 0 { "if" } else { "elseif" };
                ps.push_str(&format!(
                    "  {keyword} ($line.Contains({})) {{\r\n",
                    ps_quote(needle)
                ));
                for line in lines {
                    ps.push_str(&ps_print(script, line, &ps_reply(line), writer)?);
                }
                ps.push_str("  }\r\n");
            }
        }
        for (needle, code) in &script.exits {
            ps.push_str(&format!(
                "  if ($line.Contains({})) {{ exit {code} }}\r\n",
                ps_quote(needle)
            ));
        }
        ps.push_str("}\r\n");
        if script.stay_after_eof {
            ps.push_str("Start-Sleep -Seconds 60\r\n");
        }
        ps.push_str(&format!("exit {}\r\n", script.exit_code));

        write_ps_cli(dir, name, &ps)
    }

    /// Writes `name.ps1` holding `ps`, and `name.cmd`, which runs it; returns the latter's path.
    fn write_ps_cli(dir: &Path, name: &str, ps: &str) -> io::Result<PathBuf> {
        let cli = dir.join(format!("{name}.cmd"));
        // Windows PowerShell 5.1 reads a .ps1 without a BOM in the ANSI code page.
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(ps.as_bytes());
        fs::write(dir.join(format!("{name}.ps1")), bytes)?;
        fs::write(
            &cli,
            format!(
                "@\"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile \
                 -NonInteractive -ExecutionPolicy Bypass -File \"%~dp0{name}.ps1\" %*\r\n\
                 @exit /b %ERRORLEVEL%\r\n"
            ),
        )?;
        Ok(cli)
    }

    /// See `crate::testing::write_state_cli`: `name.cmd` runs `name.ps1`.
    pub(crate) fn write_state_cli(
        dir: &Path,
        name: &str,
        rules: &[crate::testing::StateRule],
    ) -> io::Result<PathBuf> {
        use crate::testing::{NO_RULE, When, script_path};
        let rec = crate::testing::recording_path(&dir.join(format!("{name}.cmd")));
        let mut ps = String::from(PS_PRELUDE);
        ps.push_str(&format!(
            "$base = {}\r\n$n = 1\r\nwhile (Test-Path -LiteralPath \"$base.$n\") {{ $n++ }}\r\n\
             $rec = \"$base.$n\"\r\n",
            ps_quote(script_path(&rec)?)
        ));
        ps.push_str(PS_RECORD);
        ps.push_str("$given = [string]::Join(\"`0\", $argv, $first, $argv.Length - $first)\r\n");
        ps.push_str("$count = $argv.Length - $first\r\n");
        let mut on_args = String::new();
        let mut on_line = String::new();
        for rule in rules {
            let mut tests = Vec::new();
            for path in &rule.exists {
                tests.push(format!(
                    "(Test-Path -LiteralPath {})",
                    ps_quote(script_path(path)?)
                ));
            }
            for path in &rule.missing {
                tests.push(format!(
                    "-not (Test-Path -LiteralPath {})",
                    ps_quote(script_path(path)?)
                ));
            }
            match &rule.when {
                When::Args(args) => {
                    tests.push(format!("$count -eq {}", args.len()));
                    let args: Vec<String> = args.iter().map(|a| ps_quote(a)).collect();
                    tests.push(format!("$given -ceq (@({}) -join \"`0\")", args.join(", ")));
                    on_args.push_str(&format!(
                        "if ({}) {{\r\n{}",
                        tests.join(" -and "),
                        ps_changes(&rule.changes)?
                    ));
                    for (text, writer) in [(&rule.stdout, "$out"), (&rule.stderr, "$err")] {
                        on_args.push_str(&format!("{writer}.Write({})\r\n", ps_quote(text)));
                    }
                    if rule.reads_stdin {
                        on_args.push_str("Read-Lines\r\n");
                    }
                    if rule.hangs {
                        on_args.push_str("Start-Sleep -Seconds 60\r\n");
                    }
                    on_args.push_str(&format!("exit {}\r\n}}\r\n", rule.exit_code));
                }
                When::Line(parts) => {
                    for part in parts {
                        tests.push(format!("$line.Contains({})", ps_quote(part)));
                    }
                    tests.push("$true".to_string());
                    on_line.push_str(&format!(
                        "if ({}) {{\r\n{}",
                        tests.join(" -and "),
                        ps_changes(&rule.changes)?
                    ));
                    for (text, writer) in [(&rule.stdout, "$out"), (&rule.stderr, "$err")] {
                        on_line.push_str(&format!("{writer}.Write({})\r\n", ps_reply(text)));
                    }
                    if rule.hangs {
                        on_line.push_str("Start-Sleep -Seconds 60\r\n");
                    }
                    on_line.push_str("continue\r\n}\r\n");
                }
            }
        }
        ps.push_str(&format!(
            "function Read-Lines {{\r\nwhile ($null -ne ($line = $in.ReadLine())) {{\r\n\
             [IO.File]::AppendAllText($rec, \"stdin`0$line`0\", $utf8)\r\n{on_line}}}\r\n}}\r\n\
             {on_args}$err.WriteLine('no rule for these arguments')\r\nexit {NO_RULE}\r\n"
        ));
        write_ps_cli(dir, name, &ps)
    }

    fn ps_changes(changes: &[crate::testing::Change]) -> io::Result<String> {
        use crate::testing::{Change, script_path};
        let mut ps = String::new();
        for change in changes {
            let (Change::Write(at, _) | Change::Remove(at) | Change::Copy { to: at, .. }) = change;
            let at = ps_quote(script_path(at)?);
            let make_parent =
                format!("[void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName({at}))");
            let remove = format!(
                "if (Test-Path -LiteralPath {at}) {{ Remove-Item -LiteralPath {at} -Recurse -Force }}"
            );
            ps.push_str(&match change {
                Change::Write(_, text) => format!(
                    "{make_parent}\r\n[IO.File]::WriteAllText({at}, {}, $utf8)\r\n",
                    ps_quote(text)
                ),
                Change::Remove(_) => format!("{remove}\r\n"),
                Change::Copy { from, .. } => format!(
                    "{remove}\r\n{make_parent}\r\n\
                     Copy-Item -LiteralPath {} -Destination {at} -Recurse -Force\r\n",
                    ps_quote(script_path(from)?)
                ),
            });
        }
        Ok(ps)
    }

    /// UTF-8 in and out, whatever the console's code pages are; every line flushed.
    const PS_PRELUDE: &str = r#"$ErrorActionPreference = 'Stop'
$utf8 = New-Object System.Text.UTF8Encoding($false)
try { [Console]::InputEncoding = $utf8 } catch {}
try { [Console]::OutputEncoding = $utf8 } catch {}
$in = New-Object System.IO.StreamReader([Console]::OpenStandardInput(), $utf8)
$out = New-Object System.IO.StreamWriter([Console]::OpenStandardOutput(), $utf8)
$out.NewLine = "`n"
$out.AutoFlush = $true
$err = New-Object System.IO.StreamWriter([Console]::OpenStandardError(), $utf8)
$err.NewLine = "`n"
$err.AutoFlush = $true
function Get-Field([string]$text, [string]$key) {
  try { $o = ConvertFrom-Json -InputObject $text } catch { return 'null' }
  if ($o -isnot [System.Management.Automation.PSCustomObject]) { return 'null' }
  $p = $o.PSObject.Properties | Where-Object { $_.Name -ceq $key } | Select-Object -First 1
  if ($null -eq $p) { return 'null' }
  $v = $p.Value
  if ($v -is [int] -or $v -is [long]) { return [string]$v }
  if ($v -is [string] -and $v -notmatch '[\\"\x00-\x1f]') { return '"' + $v + '"' }
  return 'null'
}
"#;

    /// Writes the recording's first part. The arguments are taken from the command line as
    /// .NET split it, after `-File <script>`, so PowerShell does not read `--flag` as its own.
    const PS_RECORD: &str = r#"$argv = [Environment]::GetCommandLineArgs()
$first = 0
for ($i = 0; $i -lt $argv.Length; $i++) { if ($argv[$i] -eq '-File') { $first = $i + 2; break } }
$sb = New-Object System.Text.StringBuilder
for ($i = $first; $i -lt $argv.Length; $i++) { [void]$sb.Append("arg`0$($argv[$i])`0") }
[void]$sb.Append("cwd`0$([Environment]::CurrentDirectory)`0")
[void]$sb.Append("pid`0$PID`0")
[void]$sb.Append("env`0")
foreach ($e in [Environment]::GetEnvironmentVariables().GetEnumerator()) {
  [void]$sb.Append("$($e.Key)=$($e.Value)`0")
}
[void]$sb.Append("endenv`0")
[IO.File]::WriteAllText($rec, $sb.ToString(), $utf8)
"#;
}

#[cfg(test)]
mod tests {
    use super::check::{private_file_problem, read_acl};
    use super::*;
    use crate::common::tmp_leftovers;

    #[test]
    fn absolute_paths_become_verbatim() {
        assert_eq!(
            verbatim(Path::new(r"C:\a\.\b\..\c")),
            PathBuf::from(r"\\?\C:\a\c")
        );
        assert_eq!(
            verbatim(Path::new(r"\\nas\docs\x")),
            PathBuf::from(r"\\?\UNC\nas\docs\x")
        );
        assert_eq!(verbatim(Path::new(r"C:\..")), PathBuf::from(r"\\?\C:\"));
        for same in [r"\\?\C:\a", "rel\\a", r"C:a"] {
            assert_eq!(verbatim(Path::new(same)), PathBuf::from(same));
        }
    }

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

    use std::time::{Duration, Instant};

    fn path_of(dirs: &[&Path]) -> std::ffi::OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn release_asset_name_matches_the_release() {
        let expected = if cfg!(target_arch = "x86_64") {
            Some("alweice-hub-x86_64-pc-windows-msvc.exe")
        } else {
            None
        };
        assert_eq!(crate::release_asset_name(), expected);
    }

    #[test]
    fn make_executable_sets_the_execute_bits() {
        // Windows has no execute bit: Ok, and the file is as it was.
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("tool.exe");
        fs::write(&f, b"contents").unwrap();
        crate::make_executable(&f).unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"contents");
    }

    #[test]
    fn a_sharing_violation_is_a_file_in_use() {
        assert!(crate::is_file_in_use(&io::Error::from_raw_os_error(32)));
        // ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND
        assert!(!crate::is_file_in_use(&io::Error::from_raw_os_error(5)));
        assert!(!crate::is_file_in_use(&io::Error::from_raw_os_error(2)));
        assert!(!crate::is_file_in_use(&io::Error::from(
            io::ErrorKind::NotFound
        )));
    }

    #[test]
    fn finds_exe_and_cmd_on_the_path() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        fs::write(a.path().join("foo.exe"), b"").unwrap();
        fs::write(b.path().join("bar.cmd"), b"@echo 1").unwrap();
        let path = path_of(&[a.path(), b.path()]);
        assert_eq!(
            crate::find_executable("foo", Some(&path)),
            Some(a.path().join("foo.exe"))
        );
        assert_eq!(
            crate::find_executable("bar", Some(&path)),
            Some(b.path().join("bar.cmd"))
        );
        assert_eq!(crate::find_executable("baz", Some(&path)), None);
        assert_eq!(crate::find_executable("foo", None), None);
        // A folder, and a file without a PATHEXT extension, are not executables.
        fs::create_dir(a.path().join("dir.exe")).unwrap();
        fs::write(a.path().join("plain"), b"").unwrap();
        assert_eq!(crate::find_executable("dir", Some(&path)), None);
        assert_eq!(crate::find_executable("plain", Some(&path)), None);
    }

    #[test]
    fn version_of_a_cmd_in_a_folder_with_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("with space & more");
        fs::create_dir(&sub).unwrap();
        let cmd = sub.join("foo.cmd");
        fs::write(&cmd, "@echo off\r\necho  2.1.3 (Foo) \r\necho second\r\n").unwrap();
        assert_eq!(
            crate::run_version(&cmd, Duration::from_secs(5)).as_deref(),
            Some("2.1.3 (Foo)")
        );
    }

    #[test]
    fn a_cmd_whose_path_holds_a_percent_sign_is_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("a%PATH%b");
        fs::create_dir(&sub).unwrap();
        let cmd = sub.join("foo.cmd");
        fs::write(&cmd, "@echo 1.2.3\r\n").unwrap();
        assert_eq!(crate::run_version(&cmd, Duration::from_secs(5)), None);
        // An .exe there is run directly, without cmd: a missing one simply fails.
        assert_eq!(
            crate::run_version(&sub.join("missing.exe"), Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn failing_or_silent_cmds_have_no_version() {
        let dir = tempfile::tempdir().unwrap();
        let fail = dir.path().join("fail.cmd");
        fs::write(&fail, "@echo 1.0\r\n@exit /b 3\r\n").unwrap();
        assert_eq!(crate::run_version(&fail, Duration::from_secs(5)), None);
        let silent = dir.path().join("silent.cmd");
        // `echo.` prints an empty line (a bare `echo` with spaces may print "ECHO is off.").
        fs::write(&silent, "@echo off\r\necho.\r\necho 2.0\r\n").unwrap();
        assert_eq!(crate::run_version(&silent, Duration::from_secs(5)), None);
        assert_eq!(
            crate::run_version(&dir.path().join("missing.exe"), Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn a_cmd_that_never_ends_is_killed_at_the_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let slow = dir.path().join("slow.cmd");
        // `timeout /t` ends at once when stdin is not a console; ping waits.
        fs::write(&slow, "@ping -n 30 127.0.0.1 >nul\r\n").unwrap();
        let started = Instant::now();
        assert_eq!(crate::run_version(&slow, Duration::from_secs(1)), None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_child_left_holding_stdout_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let cmd = dir.path().join("bg.cmd");
        fs::write(&cmd, "@echo 3.4.5\r\n@start /b ping -n 30 127.0.0.1\r\n").unwrap();
        let started = Instant::now();
        assert_eq!(
            crate::run_version(&cmd, Duration::from_secs(20)).as_deref(),
            Some("3.4.5")
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn normalizes_windows_paths() {
        let home = Path::new(r"C:\Users\x");
        assert_eq!(
            crate::normalize_dir("~/.claude/", home).unwrap(),
            PathBuf::from(r"C:\Users\x\.claude")
        );
        assert_eq!(crate::normalize_dir(r"\foo", home), Err(crate::NotAbsolute));
        assert_eq!(
            crate::dir_key(Path::new(r"C:\USERS\x")),
            crate::dir_key(Path::new(r"c:\users\X"))
        );
    }

    #[test]
    fn trash_dir_is_private_hidden_and_passes_its_acl_on() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("a").join(".alweice-trash-12345678");
        create_trash_dir(&trash).unwrap();
        assert_eq!(crate::testing::trash_dir_problem(&trash).unwrap(), None);
        // What is made inside takes the same three ACEs, inherited.
        let inner = trash.join("files");
        fs::create_dir(&inner).unwrap();
        let (_, aces) = read_acl(&inner).unwrap();
        let mut which: Vec<_> = aces.iter().map(|a| (a.0, a.1, a.3)).collect();
        which.sort();
        assert_eq!(
            which,
            vec![
                (true, true, Some(0)),
                (true, true, Some(1)),
                (true, true, Some(2))
            ]
        );
        create_trash_dir(&trash).unwrap();
        assert_eq!(crate::testing::trash_dir_problem(&trash).unwrap(), None);
    }

    #[test]
    fn only_these_owners_may_keep_a_trash_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = OpenOptions::new()
            .access_mode(READ_CONTROL.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(dir.path())
            .unwrap();
        let mine = owner_of(HANDLE(file.as_raw_handle())).unwrap();
        let allowed = private_sids().unwrap();
        assert!(owner_allowed(&mine, &allowed));
        let everyone = well_known_sid(windows::Win32::Security::WinWorldSid).unwrap();
        assert!(!owner_allowed(&everyone, &allowed));
        let users = well_known_sid(windows::Win32::Security::WinBuiltinUsersSid).unwrap();
        assert!(!owner_allowed(&users, &allowed));
    }

    #[test]
    fn a_plain_folder_is_not_a_trash_folder() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("plain");
        fs::create_dir(&plain).unwrap();
        assert!(crate::testing::trash_dir_problem(&plain).unwrap().is_some());
    }

    #[test]
    fn verbatim_roots_are_written_as_the_user_sees_them() {
        assert_eq!(as_user_sees(r"\\?\C:\"), r"C:\");
        assert_eq!(as_user_sees(r"\\?\UNC\nas\docs\"), r"\\nas\docs\");
        assert_eq!(as_user_sees(r"D:\mnt\"), r"D:\mnt\");
    }

    #[test]
    fn dir_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("a").join("data");
        create_private_dir(&sub).unwrap();
        assert!(sub.is_dir());
        create_private_dir(&sub).unwrap();
    }

    #[test]
    fn set_unix_mode_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("f");
        fs::write(&f, b"x").unwrap();
        crate::set_unix_mode(&f, 0o000).unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"x");
        assert!(!fs::metadata(&f).unwrap().permissions().readonly());
    }

    #[test]
    fn set_modified_sets_the_time_of_a_file_and_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("f");
        fs::write(&f, b"x").unwrap();
        let d = dir.path().join("d");
        fs::create_dir(&d).unwrap();
        for path in [&f, &d] {
            crate::set_modified(path, 1_766_205_600_123).unwrap();
            let got = fs::metadata(path).unwrap().modified().unwrap();
            let want = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_766_205_600_123);
            assert_eq!(got, want);
        }
    }

    #[test]
    fn make_link_makes_a_link_or_says_it_cannot() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let file_link = dir.path().join("f");
        if let Err(e) = crate::make_link(r"C:\nonexistent\x", &file_link) {
            // No Developer Mode and not an administrator: nothing is made.
            assert_eq!(e.kind(), io::ErrorKind::Unsupported, "{e}");
            assert!(fs::symlink_metadata(&file_link).is_err());
            return;
        }
        assert_eq!(
            fs::read_link(&file_link).unwrap(),
            Path::new(r"C:\nonexistent\x")
        );
        assert!(!file_link_is_dir(&file_link));
        let dir_link = dir.path().join("d");
        crate::make_link("sub", &dir_link).unwrap();
        assert_eq!(fs::read_link(&dir_link).unwrap(), Path::new("sub"));
        assert!(file_link_is_dir(&dir_link));
        let e = crate::make_link("other", &dir_link).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    }

    fn file_link_is_dir(link: &Path) -> bool {
        use std::os::windows::fs::FileTypeExt;
        fs::symlink_metadata(link)
            .unwrap()
            .file_type()
            .is_symlink_dir()
    }
}
