//! Windows implementation.

use std::ffi::{OsStr, OsString, c_void};
use std::future::Future;
use std::net::TcpStream;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawSocket;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, HANDLE, LPARAM,
    STILL_ACTIVE, WPARAM,
};
use windows::Win32::Networking::WinSock::{
    SIO_TCP_INITIAL_RTO, SOCKET, TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS,
    TCP_INITIAL_RTO_PARAMETERS, WSAIoctl,
};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Registry::{
    HKEY, REG_EXPAND_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    RegGetValueW,
};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    TerminateProcess, UpdateProcThreadAttribute,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{PCWSTR, PWSTR};

use crate::common::{
    add_entry, find_in_dirs, fits_path_entry, loopback, normalize_connect_error, port_from_argv,
    remove_entry, trimmed_dir,
};
use crate::{
    Autostart, AutostartItem, AutostartState, Linger, Net, PathEnv, Paths, Platform, PlatformError,
    Processes, Result, Session, Signals, procs,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn failed(what: &str, e: impl std::fmt::Display) -> PlatformError {
    PlatformError::Failed(format!("{what}: {e}"))
}

/// Autostart through a value under the Run key of the current user.
pub struct WindowsAutostart {
    npm: String,
    desktop: String,
}

impl WindowsAutostart {
    pub fn with_names(npm: impl Into<String>, desktop: impl Into<String>) -> WindowsAutostart {
        WindowsAutostart {
            npm: npm.into(),
            desktop: desktop.into(),
        }
    }

    fn name(&self, item: AutostartItem) -> &str {
        match item {
            AutostartItem::Npm => &self.npm,
            AutostartItem::Desktop => &self.desktop,
        }
    }
}

/// Every argument in double quotes, separated by spaces.
pub fn format_run_value(argv: &[String]) -> String {
    argv.iter()
        .map(|a| format!("\"{a}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text inside each pair of double quotes, or each run of non-blanks outside them; plus the
/// port of a trailing `--port <n>`.
pub fn parse_run_value(value: &str) -> (Vec<String>, u16) {
    let mut argv = Vec::new();
    let mut chars = value.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            argv.push(chars.by_ref().take_while(|&c| c != '"').collect());
        } else {
            let mut token = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '"' {
                    break;
                }
                token.push(c);
                chars.next();
            }
            argv.push(token);
        }
    }
    let port = port_from_argv(&argv);
    (argv, port)
}

/// The Run value format has no escapes: at logon Windows would read a `"` inside an argument, or
/// a `\` right before the closing quote, as part of the quoting.
fn fits_run_value(arg: &str) -> bool {
    !arg.contains('"') && !arg.ends_with('\\')
}

fn is_not_found(e: &windows_result::Error) -> bool {
    e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
}

impl Autostart for WindowsAutostart {
    fn query(&self, item: AutostartItem) -> Result<AutostartState> {
        let key = match windows_registry::CURRENT_USER.open(RUN_KEY) {
            Ok(key) => key,
            Err(e) if is_not_found(&e) => return Ok(AutostartState::NotRegistered),
            Err(e) => return Err(failed("cannot open the Run key", e)),
        };
        match key.get_string(self.name(item)) {
            Ok(value) => {
                let (argv, port) = parse_run_value(&value);
                Ok(AutostartState::Registered { argv, port })
            }
            Err(e) if is_not_found(&e) => Ok(AutostartState::NotRegistered),
            Err(e) => Err(failed("cannot read the Run value", e)),
        }
    }

    fn register(&self, item: AutostartItem, argv: &[String]) -> Result<()> {
        if argv.is_empty() {
            return Err(failed("cannot register", "an empty command line"));
        }
        if let Some(arg) = argv.iter().find(|a| !fits_run_value(a)) {
            return Err(failed("cannot store in a Run value", arg));
        }
        windows_registry::CURRENT_USER
            .create(RUN_KEY)
            .and_then(|key| key.set_string(self.name(item), format_run_value(argv)))
            .map_err(|e| failed("cannot write the Run value", e))
    }

    fn unregister(&self, item: AutostartItem) -> Result<()> {
        let key = match windows_registry::CURRENT_USER.create(RUN_KEY) {
            Ok(key) => key,
            Err(e) => return Err(failed("cannot open the Run key", e)),
        };
        match key.remove_value(self.name(item)) {
            Ok(()) => Ok(()),
            Err(e) if is_not_found(&e) => Ok(()),
            Err(e) => Err(failed("cannot delete the Run value", e)),
        }
    }

    fn mechanism(&self) -> &'static str {
        "logon"
    }
}

struct WindowsPaths;

impl Paths for WindowsPaths {
    fn home(&self) -> Result<PathBuf> {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| PlatformError::Failed("USERPROFILE is not set".to_string()))
    }

    fn cli_exe_name(&self) -> &'static str {
        "alweice-hub.exe"
    }

    fn background_exe_name(&self) -> &'static str {
        "alweice-hubw.exe"
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful Win32 call and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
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
pub fn command_line(exe: &Path, args: &[String]) -> Vec<u16> {
    let mut out = Vec::new();
    push_quoted(&mut out, exe.as_os_str());
    for arg in args {
        out.push(b' ' as u16);
        push_quoted(&mut out, OsStr::new(arg));
    }
    out.push(0);
    out
}

fn open_nul(access: u32) -> Result<OwnedHandle> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: true.into(),
    };
    let name = wide(OsStr::new("NUL"));
    // SAFETY: `name` is NUL-terminated and outlives the call; `sa` is a valid struct.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            Some(&sa),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|e| failed("cannot open NUL", e))?;
    Ok(OwnedHandle(handle))
}

/// A process-thread attribute list whose only attribute is the handle list.
struct HandleList {
    buf: Vec<usize>,
    _handles: Box<[HANDLE; 3]>,
}

impl HandleList {
    fn new(handles: [HANDLE; 3]) -> Result<HandleList> {
        let handles = Box::new(handles);
        let mut size = 0usize;
        // SAFETY: a size query with no list; it fails with ERROR_INSUFFICIENT_BUFFER by design.
        let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut size) };
        let mut buf = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr().cast());
        // SAFETY: `buf` has at least `size` bytes and is aligned for the list.
        unsafe { InitializeProcThreadAttributeList(Some(list), 1, None, &mut size) }
            .map_err(|e| failed("cannot create the attribute list", e))?;
        let mut this = HandleList {
            buf,
            _handles: handles,
        };
        // SAFETY: the handle array lives in `this` as long as the list does.
        unsafe {
            UpdateProcThreadAttribute(
                this.list(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some(this._handles.as_ptr().cast::<c_void>()),
                size_of::<[HANDLE; 3]>(),
                None,
                None,
            )
        }
        .map_err(|e| failed("cannot set the handle list", e))?;
        Ok(this)
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.buf.as_mut_ptr().cast())
    }
}

impl Drop for HandleList {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new`.
        unsafe { DeleteProcThreadAttributeList(self.list()) }
    }
}

/// Starts `exe` with no console, detached from this process and its job, inheriting only
/// handles to NUL as stdio. std's `Command` would let the child inherit every inheritable handle,
/// so a caller whose stdout is a pipe would not see the pipe close until the child exits.
fn spawn_detached(exe: &Path, args: &[String]) -> Result<u32> {
    let stdin = open_nul(FILE_GENERIC_READ.0)?;
    let stdout = open_nul(FILE_GENERIC_WRITE.0)?;
    let stderr = open_nul(FILE_GENERIC_WRITE.0)?;
    let mut handles = HandleList::new([stdin.0, stdout.0, stderr.0])?;

    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = stdin.0;
    si.StartupInfo.hStdOutput = stdout.0;
    si.StartupInfo.hStdError = stderr.0;
    si.lpAttributeList = handles.list();

    let app = wide(exe.as_os_str());
    let base: PROCESS_CREATION_FLAGS = CREATE_NO_WINDOW
        | DETACHED_PROCESS
        | CREATE_NEW_PROCESS_GROUP
        | EXTENDED_STARTUPINFO_PRESENT
        | CREATE_UNICODE_ENVIRONMENT;

    let create = |flags: PROCESS_CREATION_FLAGS| -> windows::core::Result<PROCESS_INFORMATION> {
        // CreateProcessW may write to the command line buffer, so each attempt gets a fresh one.
        let mut cmd = command_line(exe, args);
        let mut pi = PROCESS_INFORMATION::default();
        // SAFETY: every pointer refers to a live, NUL-terminated buffer or initialised struct.
        unsafe {
            CreateProcessW(
                PCWSTR(app.as_ptr()),
                Some(PWSTR(cmd.as_mut_ptr())),
                None,
                None,
                true,
                flags,
                None,
                PCWSTR::null(),
                &si.StartupInfo,
                &mut pi,
            )
        }?;
        Ok(pi)
    };

    // A job that forbids breakaway makes the first attempt fail with access denied.
    let pi = create(base | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| create(base))
        .map_err(|e| failed(&format!("cannot start {}", exe.display()), e))?;
    drop(OwnedHandle(pi.hThread));
    drop(OwnedHandle(pi.hProcess));
    Ok(pi.dwProcessId)
}

fn kill_force(pid: u32) -> Result<()> {
    // OpenProcess(0) fails with ERROR_INVALID_PARAMETER, which would read as "already gone".
    if pid == 0 {
        return Err(failed("not a process id", pid));
    }
    // SAFETY: plain Win32 call; the returned handle is owned below.
    let handle = match unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    } {
        Ok(h) => OwnedHandle(h),
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
        Err(e) => return Err(failed(&format!("cannot open process {pid}"), e)),
    };
    // SAFETY: `handle` is a live process handle with PROCESS_TERMINATE access.
    let Err(e) = (unsafe { TerminateProcess(handle.0, 1) }) else {
        return Ok(());
    };
    // Measured: TerminateProcess on a process that has just exited (handle still open) fails with
    // access denied although the process is gone, so check whether it is still running.
    let mut code = 0u32;
    // SAFETY: `handle` has PROCESS_QUERY_LIMITED_INFORMATION access; `code` is a valid out pointer.
    let still_running = unsafe { GetExitCodeProcess(handle.0, &mut code) }.is_err()
        || code == STILL_ACTIVE.0 as u32;
    if still_running {
        Err(failed(&format!("cannot terminate process {pid}"), e))
    } else {
        Ok(())
    }
}

struct WindowsProcesses;

impl Processes for WindowsProcesses {
    fn is_alive(&self, pid: u32) -> bool {
        procs::is_alive(pid)
    }

    fn start_time(&self, pid: u32) -> Option<SystemTime> {
        procs::start_time(pid)
    }

    fn exe_path(&self, pid: u32) -> Option<PathBuf> {
        procs::exe_path(pid)
    }

    fn exe_paths(&self) -> Vec<PathBuf> {
        procs::exe_paths()
    }

    fn kill_force(&self, pid: u32) -> Result<()> {
        kill_force(pid)
    }

    fn spawn_detached(&self, exe: &Path, args: &[String]) -> Result<u32> {
        spawn_detached(exe, args)
    }

    fn terminate_self(&self) -> ! {
        // SAFETY: the pseudo handle of the current process needs no closing.
        let _ = unsafe { TerminateProcess(GetCurrentProcess(), 1) };
        std::process::abort()
    }
}

struct WindowsSignals;

impl Signals for WindowsSignals {
    fn wait_for_stop_signal(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        use tokio::signal::windows::{ctrl_c, ctrl_close};
        Box::pin(async {
            // A source that cannot be registered (alweice-hubw has no console) never fires.
            let on_ctrl_c = async {
                match ctrl_c() {
                    Ok(mut s) => {
                        if s.recv().await.is_none() {
                            std::future::pending::<()>().await;
                        }
                    }
                    Err(e) => {
                        eprintln!("Ctrl+C will not stop the hub: {e}");
                        std::future::pending::<()>().await;
                    }
                }
            };
            let on_close = async {
                match ctrl_close() {
                    Ok(mut s) => {
                        if s.recv().await.is_none() {
                            std::future::pending::<()>().await;
                        }
                    }
                    Err(e) => {
                        eprintln!("Closing the console will not stop the hub: {e}");
                        std::future::pending::<()>().await;
                    }
                }
            };
            tokio::select! {
                () = on_ctrl_c => {}
                () = on_close => {}
            }
        })
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let normal = |p: &Path| trimmed_dir(p).replace('/', "\\").to_lowercase();
    normal(a) == normal(b)
}

/// Searches a PATH value for `alweice-hub.exe` or `alweice-hub.cmd` (PATHEXT order). Quoted entries are unquoted
/// by `split_paths`.
pub fn find_in(path_var: &OsStr, exclude_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_in_dirs(
        std::env::split_paths(path_var),
        &["alweice-hub.exe", "alweice-hub.cmd"],
        exclude_dirs,
        same_dir,
    )
}

/// Where the user's own PATH lives. Tests point this at a key of their own.
pub(crate) struct UserPathValue<'a> {
    /// Under HKEY_CURRENT_USER.
    pub key: &'a str,
    pub name: &'a str,
    /// Tell running programs (Explorer) that the environment changed.
    pub broadcast: bool,
}

const USER_PATH: UserPathValue<'static> = UserPathValue {
    key: "Environment",
    name: "Path",
    broadcast: true,
};

/// The value's text exactly as stored (`%VAR%` not expanded) and whether it is REG_EXPAND_SZ;
/// `None` when there is no such value.
fn read_raw_string(key: &windows_registry::Key, name: &str) -> Result<Option<(String, bool)>> {
    let name_w = wide(OsStr::new(name));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let hkey = HKEY(key.as_raw());
    let mut buf: Vec<u16> = Vec::new();
    loop {
        let mut ty = REG_VALUE_TYPE::default();
        let mut bytes = (buf.len() * 2) as u32;
        let data = if buf.is_empty() {
            None
        } else {
            Some(buf.as_mut_ptr().cast::<c_void>())
        };
        // SAFETY: `name_w` is NUL-terminated; `data` points to `bytes` writable bytes or is null.
        let status = unsafe {
            RegGetValueW(
                hkey,
                PCWSTR::null(),
                PCWSTR(name_w.as_ptr()),
                flags,
                Some(&mut ty),
                data,
                Some(&mut bytes),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        let too_small = status == ERROR_MORE_DATA || (status.is_ok() && data.is_none());
        if too_small {
            // The value may grow between the two calls; ask again with the size just reported.
            buf = vec![0; (bytes as usize).div_ceil(2) + 1];
            continue;
        }
        if status.is_err() {
            return Err(failed(
                &format!("cannot read {name}"),
                windows::core::Error::from_hresult(status.to_hresult()),
            ));
        }
        let len = (bytes as usize / 2).min(buf.len());
        let text = &buf[..len];
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let value = String::from_utf16(&text[..end])
            .map_err(|_| failed(&format!("cannot read {name}"), "not valid UTF-16"))?;
        return Ok(Some((value, ty == REG_EXPAND_SZ)));
    }
}

fn broadcast_environment_change() {
    let what = wide(OsStr::new("Environment"));
    let mut result = 0usize;
    // SAFETY: `what` is NUL-terminated and outlives the call; the result pointer is valid.
    // A program that does not answer within 5 s is skipped; failing to notify changes nothing.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(what.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            5000,
            Some(&mut result),
        );
    }
}

fn dir_text(dir: &Path) -> Result<&str> {
    dir.to_str()
        .filter(|d| fits_path_entry(d))
        .ok_or_else(|| failed("cannot store in PATH", dir.display()))
}

pub(crate) fn add_user_path_in(at: &UserPathValue, dir: &Path) -> Result<()> {
    let dir = dir_text(dir)?;
    let key = windows_registry::CURRENT_USER
        .create(at.key)
        .map_err(|e| failed("cannot open the environment key", e))?;
    // A missing value is created as REG_EXPAND_SZ, the type Windows itself uses for Path.
    let (raw, expand) = read_raw_string(&key, at.name)?.unwrap_or((String::new(), true));
    let Some(changed) = add_entry(&raw, dir) else {
        return Ok(());
    };
    write_string(&key, at, &changed, expand)
}

pub(crate) fn remove_user_path_in(at: &UserPathValue, dir: &Path) -> Result<()> {
    let dir = dir_text(dir)?;
    let key = match windows_registry::CURRENT_USER
        .options()
        .read()
        .write()
        .open(at.key)
    {
        Ok(key) => key,
        Err(e) if is_not_found(&e) => return Ok(()),
        Err(e) => return Err(failed("cannot open the environment key", e)),
    };
    let Some((raw, expand)) = read_raw_string(&key, at.name)? else {
        return Ok(());
    };
    let Some(changed) = remove_entry(&raw, dir) else {
        return Ok(());
    };
    write_string(&key, at, &changed, expand)
}

fn write_string(
    key: &windows_registry::Key,
    at: &UserPathValue,
    value: &str,
    expand: bool,
) -> Result<()> {
    let written = if expand {
        key.set_expand_string(at.name, value)
    } else {
        key.set_string(at.name, value)
    };
    written.map_err(|e| failed(&format!("cannot write {}", at.name), e))?;
    if at.broadcast {
        broadcast_environment_change();
    }
    Ok(())
}

struct WindowsPathEnv;

impl PathEnv for WindowsPathEnv {
    fn find_other_cli(&self, exclude_dirs: &[PathBuf]) -> Result<Option<PathBuf>> {
        Ok(std::env::var_os("PATH").and_then(|path| find_in(&path, exclude_dirs)))
    }

    fn add_user_path(&self, dir: &Path) -> Result<()> {
        add_user_path_in(&USER_PATH, dir)
    }

    fn remove_user_path(&self, dir: &Path) -> Result<()> {
        remove_user_path_in(&USER_PATH, dir)
    }
}

fn interactive_desktop_from(get: impl Fn(&str) -> Option<OsString>) -> bool {
    !["SSH_CONNECTION", "SSH_TTY"]
        .iter()
        .any(|name| get(name).is_some_and(|v| !v.is_empty()))
}

struct WindowsSession;

impl Session for WindowsSession {
    fn has_interactive_desktop(&self) -> bool {
        interactive_desktop_from(|name| std::env::var_os(name))
    }
}

struct NoLinger;

impl Linger for NoLinger {
    fn lingering(&self) -> Option<bool> {
        None
    }
}

/// Measured on Windows 11: connecting to a loopback port nobody listens on takes about 2 s
/// before "refused" (the SYN is retransmitted after the RST). With SIO_TCP_INITIAL_RTO set to
/// no SYN retransmissions it takes about 0.2 ms.
pub(crate) fn connect_loopback(port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    let params = TCP_INITIAL_RTO_PARAMETERS {
        Rtt: u16::MAX,
        MaxSynRetransmissions: TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS as u8,
    };
    let mut returned = 0u32;
    // SAFETY: the input buffer is a live struct of the given size; no output buffer.
    // A failure only makes refused connections slow, so its result is ignored.
    unsafe {
        WSAIoctl(
            SOCKET(socket.as_raw_socket() as usize),
            SIO_TCP_INITIAL_RTO,
            Some((&raw const params).cast::<c_void>()),
            size_of::<TCP_INITIAL_RTO_PARAMETERS>() as u32,
            None,
            0,
            &mut returned,
            None,
            None,
        );
    }
    socket
        .connect_timeout(&loopback(port).into(), timeout)
        .map_err(normalize_connect_error)?;
    Ok(socket.into())
}

#[cfg(feature = "desktop")]
const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

#[cfg(feature = "desktop")]
pub(crate) struct WindowsTrayTheme;

#[cfg(feature = "desktop")]
impl crate::TrayTheme for WindowsTrayTheme {
    fn is_light_taskbar(&self) -> bool {
        windows_registry::CURRENT_USER
            .open(PERSONALIZE_KEY)
            .and_then(|key| key.get_u32("SystemUsesLightTheme"))
            .is_ok_and(|v| v == 1)
    }
}

struct WindowsNet;

impl Net for WindowsNet {
    fn connect_loopback(&self, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
        connect_loopback(port, timeout)
    }
}

pub(crate) fn native(service_name: Option<String>, data_dir_override: Option<PathBuf>) -> Platform {
    let autostart = match service_name {
        Some(name) => WindowsAutostart::with_names(name.clone(), format!("{name}-desktop")),
        None => WindowsAutostart::with_names("AlweiceHub", "AlweiceHubDesktop"),
    };
    Platform {
        autostart: Box::new(autostart),
        paths: Box::new(WindowsPaths),
        processes: Box::new(WindowsProcesses),
        signals: Box::new(WindowsSignals),
        path_env: Box::new(WindowsPathEnv),
        session: Box::new(WindowsSession),
        linger: Box::new(NoLinger),
        net: Box::new(WindowsNet),
        #[cfg(feature = "desktop")]
        tray_theme: Box::new(WindowsTrayTheme),
        data_dir_override,
    }
}

#[cfg(test)]
mod tests;
