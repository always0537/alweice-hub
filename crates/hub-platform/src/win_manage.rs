//! Windows: processes (creation time, alive, terminate, detached start), the Run value that
//! starts a program at login, and the console window. systemd and linger do not exist here.

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, FILETIME, HANDLE,
    WAIT_TIMEOUT, WIN32_ERROR,
};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Console::GetConsoleWindow;
use windows::Win32::System::JobObjects::{
    IsProcessInJob, JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    QueryInformationJobObject,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_EXPAND_SZ, REG_ROUTINE_FLAGS, REG_SZ,
    REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_BINARY, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetProcessTimes,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS,
    PROCESS_CREATE_PROCESS, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

pub(crate) const HAS_RUN_VALUES: bool = true;

pub(crate) const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub(crate) const STARTUP_APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

pub(crate) struct OwnedHandle(pub(crate) HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful Win32 call and is closed exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn win32_error(err: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(err.0 as i32)
}

pub(crate) fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// A handle to a running process with the given rights; `None` when there is no such process
/// (or it has exited and only its handle lingers).
pub(crate) fn open_running(
    pid: u32,
    rights: windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS,
) -> Option<OwnedHandle> {
    // OpenProcess(0) would open the System Idle Process.
    if pid == 0 {
        return None;
    }
    // SAFETY: plain Win32 call; the handle is owned by the returned value.
    let handle =
        OwnedHandle(unsafe { OpenProcess(rights | PROCESS_SYNCHRONIZE, false, pid) }.ok()?);
    // A process that has exited is signaled; one that runs is not.
    // SAFETY: the handle is open with SYNCHRONIZE.
    let running = unsafe { WaitForSingleObject(handle.0, 0) } == WAIT_TIMEOUT;
    running.then_some(handle)
}

/// FILETIME (100 ns since 1601-01-01) → milliseconds since 1970-01-01.
fn filetime_to_unix_ms(ft: FILETIME) -> Option<u64> {
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let ticks = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    ticks.checked_sub(EPOCH_DIFF_100NS).map(|t| t / 10_000)
}

pub(crate) fn process_started_at(pid: u32) -> Option<u64> {
    let handle = open_running(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: the handle is open with PROCESS_QUERY_LIMITED_INFORMATION; all four are out values.
    unsafe { GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    filetime_to_unix_ms(created)
}

/// A process this one may not open (one started as administrator, seen from a terminal that is
/// not) counts as alive: OpenProcess says access denied only for a pid that exists, and
/// "invalid parameter" for one that does not.
pub(crate) fn is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    // SAFETY: plain Win32 call; the handle is owned by `OwnedHandle`.
    match unsafe { OpenProcess(rights, false, pid) } {
        Ok(handle) => {
            let handle = OwnedHandle(handle);
            // SAFETY: the handle is open with SYNCHRONIZE.
            let state = unsafe { WaitForSingleObject(handle.0, 0) };
            state == WAIT_TIMEOUT
        }
        Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

pub(crate) fn terminate(pid: u32) -> io::Result<()> {
    let Some(handle) = open_running(pid, PROCESS_TERMINATE) else {
        // Gone already (or never there): nothing to end.
        return Ok(());
    };
    // SAFETY: the handle is open with PROCESS_TERMINATE.
    match unsafe { TerminateProcess(handle.0, 1) } {
        Ok(()) => Ok(()),
        // Terminating a process that is exiting right now fails with access denied.
        Err(_) if unsafe { WaitForSingleObject(handle.0, 0) } != WAIT_TIMEOUT => Ok(()),
        Err(e) => Err(io::Error::other(format!("cannot end process {pid}: {e}"))),
    }
}

/// Appends `arg` in double quotes, escaped so that `CommandLineToArgvW` reads it back unchanged.
fn push_quoted(out: &mut Vec<u16>, arg: &OsStr) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    out.push(QUOTE);
    let mut backslashes = 0;
    for c in arg.encode_wide() {
        if c == BACKSLASH {
            backslashes += 1;
            continue;
        }
        let repeat = if c == QUOTE {
            backslashes * 2 + 1
        } else {
            backslashes
        };
        out.extend(std::iter::repeat_n(BACKSLASH, repeat));
        out.push(c);
        backslashes = 0;
    }
    out.extend(std::iter::repeat_n(BACKSLASH, backslashes * 2));
    out.push(QUOTE);
}

/// The NUL-terminated command line for `CreateProcessW`.
pub(crate) fn command_line(exe: &Path, args: &[OsString]) -> Vec<u16> {
    let mut out = Vec::new();
    push_quoted(&mut out, exe.as_os_str());
    for arg in args {
        out.push(b' ' as u16);
        push_quoted(&mut out, arg);
    }
    out.push(0);
    out
}

/// This process's environment without the `remove` names and with `set` added, a later one
/// replacing an earlier one of that name (names are compared ignoring case, as Windows does), as
/// a Unicode environment block: `NAME=value\0...\0\0`, sorted by name.
pub(crate) fn environment_block(remove: &[&str], set: &[(&str, &OsStr)]) -> Vec<u16> {
    let mut vars: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| {
            !remove
                .iter()
                .any(|r| name.to_string_lossy().eq_ignore_ascii_case(r))
        })
        .collect();
    for (name, value) in set {
        vars.retain(|(n, _)| !n.to_string_lossy().eq_ignore_ascii_case(name));
        vars.push((OsString::from(name), value.to_os_string()));
    }
    vars.sort_by_key(|(name, _)| name.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (name, value) in vars {
        block.extend(name.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// NUL, opened as an inheritable handle (only handles in the list below are inherited).
fn open_nul(access: u32) -> io::Result<OwnedHandle> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: true.into(),
    };
    // SAFETY: the name is a NUL-terminated string that outlives the call; `sa` is valid.
    let handle = unsafe {
        CreateFileW(
            &HSTRING::from("NUL"),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            Some(&sa),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| io::Error::other(format!("cannot open NUL: {e}")))?;
    Ok(OwnedHandle(handle))
}

/// A process-thread attribute list with one attribute.
pub(crate) struct AttributeList(Vec<usize>);

impl AttributeList {
    /// # Safety
    /// `value` and `size` must be what `attribute` takes; what `value` points at must stay valid
    /// as long as the list.
    pub(crate) unsafe fn new(
        attribute: u32,
        value: *const c_void,
        size: usize,
    ) -> io::Result<AttributeList> {
        let mut bytes = 0usize;
        // SAFETY: a size query with no list; it fails with ERROR_INSUFFICIENT_BUFFER by design.
        let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut bytes) };
        let mut buf = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr().cast());
        // SAFETY: `buf` has at least `bytes` bytes and is aligned for the list.
        unsafe { InitializeProcThreadAttributeList(Some(list), 1, None, &mut bytes) }
            .map_err(|e| io::Error::other(format!("cannot create the attribute list: {e}")))?;
        // Owned from here on, so it is deleted when the attribute cannot be set.
        let mut this = AttributeList(buf);
        // SAFETY: the list is initialised with room for one attribute; the caller vouches for
        // the value.
        unsafe {
            UpdateProcThreadAttribute(
                this.list(),
                0,
                attribute as usize,
                Some(value),
                size,
                None,
                None,
            )
        }
        .map_err(|e| io::Error::other(format!("cannot set the process attribute: {e}")))?;
        Ok(this)
    }

    pub(crate) fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.0.as_mut_ptr().cast())
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new`.
        unsafe { DeleteProcThreadAttributeList(self.list()) }
    }
}

/// No systemd here: `spawn_detached`.
pub(crate) fn spawn_outside_service(
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env_remove: &[&str],
    _under_service: bool,
) -> io::Result<u32> {
    spawn_detached(exe, args, cwd, env_remove)
}

/// Starts `exe` with no console, in a new process group, out of this process's job when the job
/// allows it, with NUL as stdin, stdout and stderr and no other inherited handle. std's
/// `Command` would let the child inherit every inheritable handle, so a caller whose stdout is
/// a pipe would not see the pipe close until the child exits.
pub(crate) fn spawn_detached(
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env_remove: &[&str],
) -> io::Result<u32> {
    let stdin = open_nul(FILE_GENERIC_READ.0)?;
    let stdout = open_nul(FILE_GENERIC_WRITE.0)?;
    let stderr = open_nul(FILE_GENERIC_WRITE.0)?;
    let inherited = [stdin.0, stdout.0, stderr.0];
    // SAFETY: this attribute takes an array of handles; `inherited` outlives the list.
    let mut attributes = unsafe {
        AttributeList::new(
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            inherited.as_ptr().cast(),
            size_of_val(&inherited),
        )
    }?;

    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = stdin.0;
    si.StartupInfo.hStdOutput = stdout.0;
    si.StartupInfo.hStdError = stderr.0;
    si.lpAttributeList = attributes.list();

    let create = |flags| create_background(exe, args, cwd, env_remove, &si, true, flags);
    // A job that forbids breakaway makes the first attempt fail with access denied.
    match create(CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => create(Default::default()),
        other => other,
    }
    .map_err(|e| io::Error::other(format!("cannot start {}: {e}", exe.display())))
}

/// See `crate::Platform::spawn_beside`.
pub(crate) fn spawn_beside(
    beside: u32,
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env_remove: &[&str],
) -> io::Result<u32> {
    let parent = open_running(beside, PROCESS_CREATE_PROCESS).ok_or_else(|| {
        io::Error::other(format!(
            "cannot start {} beside process {beside}: it has exited or may not be used",
            exe.display()
        ))
    })?;
    // SAFETY: this attribute takes a process handle; `parent.0` outlives the list.
    let mut attributes = unsafe {
        AttributeList::new(
            PROC_THREAD_ATTRIBUTE_PARENT_PROCESS,
            (&raw const parent.0).cast(),
            size_of::<HANDLE>(),
        )
    }?;
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // The three handles stay empty: handles would be inherited from `beside`, where the ones of
    // this process mean nothing.
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.lpAttributeList = attributes.list();
    create_background(exe, args, cwd, env_remove, &si, false, Default::default())
        .map_err(|e| io::Error::other(format!("cannot start {}: {e}", exe.display())))
}

/// Starts `exe` with no console, in a new process group and with this process's environment
/// minus `env_remove`; its process id. The attribute list in `si` must be live.
fn create_background(
    exe: &Path,
    args: &[OsString],
    cwd: &Path,
    env_remove: &[&str],
    si: &STARTUPINFOEXW,
    inherit_handles: bool,
    flags: PROCESS_CREATION_FLAGS,
) -> windows::core::Result<u32> {
    let app = wide(exe.as_os_str());
    let dir = wide(cwd.as_os_str());
    let env = environment_block(env_remove, &[]);
    let mut cmd = command_line(exe, args);
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: every pointer refers to a live, NUL-terminated buffer or initialised struct; the
    // caller keeps the attribute list in `si`.
    unsafe {
        CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            inherit_handles,
            flags
                | CREATE_NO_WINDOW
                | DETACHED_PROCESS
                | CREATE_NEW_PROCESS_GROUP
                | EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT,
            Some(env.as_ptr().cast()),
            PCWSTR(dir.as_ptr()),
            &si.StartupInfo,
            &mut pi,
        )
    }?;
    drop(OwnedHandle(pi.hThread));
    drop(OwnedHandle(pi.hProcess));
    Ok(pi.dwProcessId)
}

/// A REG_SZ or REG_BINARY value under HKCU\`key`; `None` when the key or value is missing.
fn get_value(key: &str, name: &str, binary: bool) -> io::Result<Option<Vec<u8>>> {
    let key = HSTRING::from(key);
    let name = HSTRING::from(name);
    let flags = if binary {
        RRF_RT_REG_BINARY
    } else {
        RRF_RT_REG_SZ
    };
    let mut len = 0u32;
    // SAFETY: a size query: no data pointer, `len` receives the size in bytes.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            flags,
            None,
            None,
            Some(&mut len),
        )
    };
    if err == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(win32_error(err));
    }
    let mut buf = vec![0u8; len as usize];
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: `buf` holds `len` bytes.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            flags,
            Some(&mut kind),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if err == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(win32_error(err));
    }
    buf.truncate(len as usize);
    Ok(Some(buf))
}

fn set_value(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> io::Result<()> {
    // SAFETY: `data` is valid for its length; RegSetKeyValueW creates the key when missing.
    let err = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            kind.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(win32_error(err));
    }
    Ok(())
}

fn remove_value(key: &str, name: &str) -> io::Result<()> {
    // SAFETY: plain Win32 call with NUL-terminated strings.
    let err =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name)) };
    if err == ERROR_SUCCESS || err == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(win32_error(err))
    }
}

pub(crate) fn run_value_get(name: &str) -> io::Result<Option<String>> {
    Ok(get_value(RUN_KEY, name, false)?.map(|bytes| utf16_text(&bytes)))
}

pub(crate) fn run_value_set(name: &str, command: &str) -> io::Result<()> {
    set_value(RUN_KEY, name, REG_SZ, &utf16_bytes(command))
}

pub(crate) fn run_value_remove(name: &str) -> io::Result<()> {
    remove_value(RUN_KEY, name)
}

/// Task Manager's Startup tab keeps a REG_BINARY of the same name under StartupApproved\Run;
/// an odd first byte (0x03, ...) means the user disabled it there.
pub(crate) fn run_value_disabled_in_task_manager(name: &str) -> bool {
    matches!(get_value(STARTUP_APPROVED_KEY, name, true), Ok(Some(b)) if b.first().is_some_and(|x| x % 2 == 1))
}

/// Windows counts a Run value without a StartupApproved value as enabled.
pub(crate) fn run_value_enable_in_task_manager(name: &str) -> io::Result<()> {
    remove_value(STARTUP_APPROVED_KEY, name)
}

/// Whether a job with these limits ends its processes when its last handle closes and lets none
/// of them leave.
fn job_binds(flags: JOB_OBJECT_LIMIT) -> bool {
    let has = |f: JOB_OBJECT_LIMIT| flags.0 & f.0 != 0;
    has(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
        && !has(JOB_OBJECT_LIMIT_BREAKAWAY_OK)
        && !has(JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)
}

pub(crate) fn bound_to_session() -> bool {
    let mut in_job = windows::core::BOOL::default();
    // SAFETY: the pseudo handle of this process needs no closing; `in_job` outlives the call.
    if unsafe { IsProcessInJob(GetCurrentProcess(), None, &mut in_job) }.is_err()
        || !in_job.as_bool()
    {
        return false;
    }
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: no job handle asks about the job this process is in; `info` is the struct this
    // information class expects, with its size.
    let read = unsafe {
        QueryInformationJobObject(
            None,
            JobObjectExtendedLimitInformation,
            (&raw mut info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            None,
        )
    };
    read.is_ok() && job_binds(info.BasicLimitInformation.LimitFlags)
}

pub(crate) fn has_console_window() -> bool {
    // SAFETY: plain Win32 call without arguments.
    !unsafe { GetConsoleWindow() }.is_invalid()
}

/// UTF-16LE registry bytes up to the first NUL.
fn utf16_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// `text` as NUL-terminated UTF-16LE registry bytes.
fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A `REG_SZ` or `REG_EXPAND_SZ` value as stored (`%...%` not expanded), and whether it is
/// `REG_EXPAND_SZ`; `None` when the key or value is missing.
fn get_string_raw(root: HKEY, key: &str, name: &str) -> io::Result<Option<(String, bool)>> {
    let key = HSTRING::from(key);
    let name = HSTRING::from(name);
    let flags = REG_ROUTINE_FLAGS(RRF_RT_REG_SZ.0 | RRF_RT_REG_EXPAND_SZ.0 | RRF_NOEXPAND.0);
    let mut len = 0u32;
    // SAFETY: a size query: no data pointer, `len` receives the size in bytes.
    let err = unsafe { RegGetValueW(root, &key, &name, flags, None, None, Some(&mut len)) };
    if err == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(win32_error(err));
    }
    let mut buf = vec![0u8; len as usize];
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: `buf` holds `len` bytes.
    let err = unsafe {
        RegGetValueW(
            root,
            &key,
            &name,
            flags,
            Some(&mut kind),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if err == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(win32_error(err));
    }
    buf.truncate(len as usize);
    Ok(Some((utf16_text(&buf), kind == REG_EXPAND_SZ)))
}

pub(crate) fn windows_build() -> Option<u32> {
    let (text, _) = get_string_raw(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
    )
    .ok()??;
    text.trim().parse().ok()
}

/// Where the user's environment variables live, under HKCU.
const ENV_KEY: &str = "Environment";

pub(crate) fn env_value(name: &str) -> io::Result<Option<(String, bool)>> {
    get_string_raw(HKEY_CURRENT_USER, ENV_KEY, name)
}

pub(crate) fn set_env_value(name: &str, text: &str, expand: bool) -> io::Result<()> {
    let kind = if expand { REG_EXPAND_SZ } else { REG_SZ };
    set_value(ENV_KEY, name, kind, &utf16_bytes(text))
}

pub(crate) fn remove_env_value(name: &str) -> io::Result<()> {
    remove_value(ENV_KEY, name)
}

/// Tells running programs (Explorer, and through it new terminals) that the user's environment
/// changed; one that does not answer within 5 s is skipped.
fn broadcast_environment_change() {
    let what = wide(OsStr::new(ENV_KEY));
    // SAFETY: `what` is a NUL-terminated string that outlives the call; the result is not
    // needed.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(what.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            5000,
            None,
        )
    };
}

/// A PATH entry naming `bin`: same text ignoring case, surrounding spaces and a trailing `\`.
fn same_entry(entry: &str, bin: &str) -> bool {
    let norm = |s: &str| s.trim().trim_end_matches('\\').to_lowercase();
    !entry.trim().is_empty() && norm(entry) == norm(bin)
}

pub(crate) fn user_path_add(
    bin: &Path,
    _data_dir: &Path,
    names: &crate::OsNames,
) -> io::Result<bool> {
    let bin = bin.to_string_lossy();
    let (text, expand) = env_value(&names.path_value)?.unwrap_or((String::new(), true));
    if text.split(';').any(|e| same_entry(e, &bin)) {
        return Ok(false);
    }
    let new = if text.is_empty() || text.ends_with(';') {
        format!("{text}{bin}")
    } else {
        format!("{text};{bin}")
    };
    set_env_value(&names.path_value, &new, expand)?;
    broadcast_environment_change();
    Ok(true)
}

pub(crate) fn user_path_remove(
    bin: &Path,
    _data_dir: &Path,
    names: &crate::OsNames,
) -> io::Result<()> {
    let bin = bin.to_string_lossy();
    let Some((text, expand)) = env_value(&names.path_value)? else {
        return Ok(());
    };
    let entries: Vec<&str> = text.split(';').collect();
    let kept: Vec<&str> = entries
        .iter()
        .copied()
        .filter(|e| !same_entry(e, &bin))
        .collect();
    if kept.len() == entries.len() {
        return Ok(());
    }
    let new = kept.join(";");
    if new
        .trim_matches(|c: char| c == ';' || c.is_whitespace())
        .is_empty()
    {
        remove_env_value(&names.path_value)?;
    } else {
        set_env_value(&names.path_value, &new, expand)?;
    }
    broadcast_environment_change();
    Ok(())
}

pub(crate) fn user_path_contains(bin: &Path, _data_dir: &Path, names: &crate::OsNames) -> bool {
    let bin = bin.to_string_lossy();
    matches!(env_value(&names.path_value), Ok(Some((text, _))) if text.split(';').any(|e| same_entry(e, &bin)))
}

/// Windows keeps a running executable's file open; it cannot be deleted until the process ends.
pub(crate) const CAN_DELETE_RUNNING_EXE: bool = false;

/// What a cleanup copy's name starts with; `<prefix><pid>.exe`.
const CLEANUP_COPY_PREFIX: &str = "alweice-hub-cleanup-";

/// The name of process `pid`'s cleanup copy.
fn cleanup_copy_name(pid: u32) -> String {
    format!("{CLEANUP_COPY_PREFIX}{pid}.exe")
}

pub(crate) fn copy_self_to_temp() -> io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    let to = std::env::temp_dir().join(cleanup_copy_name(std::process::id()));
    std::fs::copy(&exe, &to)?;
    Ok(to)
}

pub(crate) fn remove_old_cleanup_copies() {
    remove_cleanup_copies_in(
        &std::env::temp_dir(),
        &cleanup_copy_name(std::process::id()),
        is_alive,
    );
}

/// Deletes every file in `dir` named `alweice-hub-cleanup-<pid>.exe` except `keep` and those
/// whose `<pid>` (the process that made the copy) is `alive`: a copy is made just before it is
/// started, so another data folder's `update` or `uninstall` may be between the two. One that
/// cannot be deleted (its cleanup is still running) is left for a later run.
fn remove_cleanup_copies_in(dir: &Path, keep: &str, alive: impl Fn(u32) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let maker = name
            .strip_prefix(CLEANUP_COPY_PREFIX)
            .and_then(|rest| rest.strip_suffix(".exe"))
            .filter(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|pid| pid.parse::<u32>().ok());
        let Some(maker) = maker else {
            continue;
        };
        if name != keep && !alive(maker) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "not available on Windows")
}

pub(crate) fn user_services_available() -> bool {
    false
}

pub(crate) fn write_user_unit(_home: &Path, _name: &str, _contents: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn user_unit_exists(_home: &Path, _name: &str) -> bool {
    false
}

pub(crate) fn enable_user_unit(_name: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn disable_user_unit(_name: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn user_unit_enabled(_name: &str) -> bool {
    false
}

pub(crate) fn start_user_unit(_name: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn stop_user_unit_no_block(_name: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn linger_enabled(_user: &str) -> bool {
    false
}

pub(crate) fn enable_linger_no_ask(_user: &str) -> io::Result<()> {
    Err(unsupported())
}

pub(crate) fn linger_without_user_bus(_user: &str) -> Option<bool> {
    None
}

pub(crate) fn current_user_name() -> io::Result<String> {
    Err(unsupported())
}

pub(crate) fn computer_name() -> io::Result<String> {
    use windows::Win32::System::SystemInformation::{
        ComputerNamePhysicalDnsHostname, GetComputerNameExW,
    };
    // A DNS label is at most 63 characters.
    let mut name = [0u16; 256];
    let mut len = name.len() as u32;
    // SAFETY: `len` is the length of `name`, which outlives the call.
    unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            Some(windows::core::PWSTR(name.as_mut_ptr())),
            &mut len,
        )
    }?;
    Ok(String::from_utf16_lossy(&name[..len as usize]))
}

/// For tests: what Task Manager writes when the user disables (or enables) the startup item.
#[cfg(any(test, feature = "fake"))]
pub(crate) fn set_startup_approved(name: &str, disabled: bool) -> io::Result<()> {
    let mut data = [0u8; 12];
    data[0] = if disabled { 0x03 } else { 0x02 };
    set_value(
        STARTUP_APPROVED_KEY,
        name,
        windows::Win32::System::Registry::REG_BINARY,
        &data,
    )
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn remove_startup_approved(name: &str) -> io::Result<()> {
    remove_value(STARTUP_APPROVED_KEY, name)
}

pub(crate) fn remove_user_unit(_home: &Path, _name: &str) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_cleanup_copies_are_removed_and_nothing_else() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let put = |name: &str| std::fs::write(d.join(name), "x").unwrap();
        put("alweice-hub-cleanup-111.exe");
        put("alweice-hub-cleanup-222.exe");
        put("alweice-hub-cleanup-333.exe");
        // Made by a process that is still running, maybe not started yet: left.
        put("alweice-hub-cleanup-888.exe");
        let untouched = [
            "alweice-hub-cleanup-.exe",
            "alweice-hub-cleanup-12a.exe",
            "alweice-hub-cleanup-444.exe.old",
            "alweice-hub-cleanup-555.txt",
            "alweice-hub.exe",
            "other-666.exe",
        ];
        for name in untouched {
            put(name);
        }
        std::fs::create_dir(d.join("alweice-hub-cleanup-777.exe")).unwrap();
        // Held without delete sharing, like a running copy: left, no error.
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(d.join("alweice-hub-cleanup-333.exe"))
            .unwrap();

        remove_cleanup_copies_in(d, &cleanup_copy_name(222), |pid| pid == 888);

        assert!(!d.join("alweice-hub-cleanup-111.exe").exists());
        assert!(d.join("alweice-hub-cleanup-222.exe").exists());
        assert!(d.join("alweice-hub-cleanup-333.exe").exists());
        assert!(d.join("alweice-hub-cleanup-888.exe").exists());
        for name in untouched {
            assert!(d.join(name).is_file(), "{name}");
        }
        assert!(d.join("alweice-hub-cleanup-777.exe").is_dir());
    }

    #[test]
    fn only_a_kill_on_close_job_without_breakaway_binds() {
        let kill = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        assert!(job_binds(kill));
        assert!(!job_binds(JOB_OBJECT_LIMIT(0)));
        assert!(!job_binds(kill | JOB_OBJECT_LIMIT_BREAKAWAY_OK));
        assert!(!job_binds(kill | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK));
        assert!(!job_binds(JOB_OBJECT_LIMIT_BREAKAWAY_OK));
    }

    #[test]
    fn filetime_conversion() {
        // 2026-12-07T00:00:00Z.
        let unix_ms: u64 = 1_796_601_600_000;
        let ticks = unix_ms * 10_000 + 116_444_736_000_000_000;
        let ft = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        assert_eq!(filetime_to_unix_ms(ft), Some(unix_ms));
        assert_eq!(filetime_to_unix_ms(FILETIME::default()), None);
    }

    #[test]
    fn command_line_quoting() {
        let line = command_line(
            Path::new(r"C:\a b\x.exe"),
            &[OsString::from("serve"), OsString::from(r#"C:\d "q"\"#)],
        );
        let text = String::from_utf16(&line[..line.len() - 1]).unwrap();
        assert_eq!(text, r#""C:\a b\x.exe" "serve" "C:\d \"q\"\\""#);
    }

    #[test]
    fn environment_block_drops_names_ignoring_case() {
        let block = environment_block(&["path"], &[]);
        let text = String::from_utf16_lossy(&block);
        assert!(text.ends_with("\0\0"));
        assert!(
            !text
                .split('\0')
                .any(|v| v.to_ascii_uppercase().starts_with("PATH=")),
            "PATH is still there"
        );
    }

    #[test]
    fn this_process_has_a_start_time_and_is_alive() {
        let me = std::process::id();
        assert!(is_alive(me));
        assert!(process_started_at(me).is_some());
        assert!(!is_alive(0));
        assert_eq!(process_started_at(0), None);
    }

    /// An administrator with SeDebugPrivilege on (an SSH session, a CI runner) opens any
    /// process; while this lives, this thread acts without it.
    struct WithoutDebugPrivilege;

    impl WithoutDebugPrivilege {
        fn on_this_thread() -> WithoutDebugPrivilege {
            use windows::Win32::Security::{
                AdjustTokenPrivileges, ImpersonateSelf, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
                SE_DEBUG_NAME, SE_PRIVILEGE_REMOVED, SecurityImpersonation,
                TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
            };
            use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

            // SAFETY: plain Win32 calls; the token handle is owned by `OwnedHandle`.
            unsafe {
                ImpersonateSelf(SecurityImpersonation).unwrap();
                let mut token = HANDLE::default();
                OpenThreadToken(
                    GetCurrentThread(),
                    TOKEN_ADJUST_PRIVILEGES,
                    true,
                    &mut token,
                )
                .unwrap();
                let token = OwnedHandle(token);
                let mut luid = Default::default();
                LookupPrivilegeValueW(None, SE_DEBUG_NAME, &mut luid).unwrap();
                let privileges = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES {
                        Luid: luid,
                        Attributes: SE_PRIVILEGE_REMOVED,
                    }],
                };
                // A token without the privilege says "not all assigned"; that is fine.
                let _ = AdjustTokenPrivileges(token.0, false, Some(&privileges), 0, None, None);
            }
            WithoutDebugPrivilege
        }
    }

    impl Drop for WithoutDebugPrivilege {
        fn drop(&mut self) {
            // SAFETY: plain Win32 call; ends the impersonation started above.
            let _ = unsafe { windows::Win32::Security::RevertToSelf() };
        }
    }

    #[test]
    fn a_process_that_may_not_be_opened_is_alive() {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Security::Authorization::{SE_KERNEL_OBJECT, SetSecurityInfo};
        use windows::Win32::Security::{
            ACL, ACL_REVISION, DACL_SECURITY_INFORMATION, InitializeAcl,
            PROTECTED_DACL_SECURITY_INFORMATION,
        };

        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        // An empty DACL lets no one open it, like an administrator's process does for a
        // terminal that is not.
        let mut buf = [0u32; 4];
        let acl = buf.as_mut_ptr().cast::<ACL>();
        // SAFETY: `buf` is large enough and aligned for an ACL with no entries.
        unsafe { InitializeAcl(acl, size_of::<ACL>() as u32, ACL_REVISION) }.unwrap();
        // SAFETY: the child's handle has full rights; `acl` points into `buf`, alive here.
        let err = unsafe {
            SetSecurityInfo(
                HANDLE(child.as_raw_handle()),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(acl),
                None,
            )
        };
        assert_eq!(err, ERROR_SUCCESS);

        let _plain = WithoutDebugPrivilege::on_this_thread();
        assert!(open_running(pid, PROCESS_QUERY_LIMITED_INFORMATION).is_none());
        assert!(is_alive(pid));

        child.kill().unwrap();
        child.wait().unwrap();
        drop(child);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while is_alive(pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!is_alive(pid));
    }
}
