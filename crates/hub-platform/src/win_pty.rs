//! Windows: shells in pseudoconsoles (ConPTY), each in a Job object that tells what it started.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_MORE_DATA, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Console::{
    COORD, CreatePseudoConsole, HPCON, ResizePseudoConsole, SetConsoleCtrlHandler,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JobObjectBasicProcessIdList, QueryInformationJobObject,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, EXTENDED_STARTUPINFO_PRESENT,
    INFINITE, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, ResumeThread,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, WaitForSingleObject,
};
use windows::core::{Owned, PCWSTR, PWSTR};

use crate::pty::{
    Open, Opened, Program, Pty, ShellInfo, check_size, closed, no_such_shell, still_running,
};
use crate::win::system_cmd;
use crate::win_manage::{
    AttributeList, command_line, environment_block, is_alive, open_running, process_started_at,
    wide,
};

#[cfg(test)]
mod tests;

/// How long the programs get to end by themselves after their terminal closed.
const GRACE: Duration = Duration::from_millis(500);
/// How long [`Pty::end`] waits in all.
const END_TIMEOUT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(20);

/// A shell of this machine and how to start it.
struct Shell {
    id: &'static str,
    name: &'static str,
    exe: PathBuf,
    args: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
}

fn installed() -> Vec<Shell> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let system = system_cmd();
    let windows_powershell = || {
        let system = system.as_deref()?.parent()?;
        Some(system.join(r"WindowsPowerShell\v1.0\powershell.exe")).filter(|p| p.is_file())
    };
    let plain = |id, name, exe| Shell {
        id,
        name,
        exe,
        args: &[],
        env: &[],
    };
    let mut shells = Vec::new();
    if let Some(exe) = on_path("pwsh.exe", &path)
        .next()
        .or_else(windows_powershell)
    {
        shells.push(plain("powershell", "PowerShell", exe));
    }
    if let Some(exe) = system.clone().filter(|p| p.is_file()) {
        shells.push(plain("cmd", "cmd", exe));
    }
    if let Some(exe) = on_path("git.exe", &path).find_map(|git| bash_of_git(&git)) {
        shells.push(Shell {
            args: &["--login", "-i"],
            // CHERE_INVOKING keeps the login scripts from changing to the home folder.
            env: &[("MSYSTEM", "MINGW64"), ("CHERE_INVOKING", "1")],
            ..plain("git-bash", "Git Bash", exe)
        });
    }
    shells
}

/// Every `file` in the folders of `path`; relative folders are skipped.
fn on_path(file: &str, path: &OsStr) -> impl Iterator<Item = PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(move |dir| dir.join(file))
        .filter(|p| p.is_file())
}

/// Git for Windows has its `git.exe` in `cmd`, `bin` or `mingw64\bin`, one or two folders below
/// the one that holds `usr\bin\bash.exe`. Not looked for in the root of a drive, where any user
/// may make a `usr` folder.
fn bash_of_git(git: &Path) -> Option<PathBuf> {
    git.ancestors()
        .skip(2)
        .take(2)
        .filter(|dir| dir.parent().is_some())
        .map(|dir| dir.join(r"usr\bin\bash.exe"))
        .find(|bash| bash.is_file())
}

pub(crate) fn shells() -> Vec<ShellInfo> {
    installed()
        .into_iter()
        .map(|s| ShellInfo {
            id: s.id,
            name: s.name.to_string(),
        })
        .collect()
}

pub(crate) fn open(o: &Open) -> io::Result<Opened> {
    let shell = installed()
        .into_iter()
        .find(|s| s.id == o.shell)
        .ok_or_else(|| no_such_shell(o.shell))?;
    let size = coord(o.cols, o.rows)?;
    let env = environment(&shell, o.env)?;

    // A Hub in the background was started in a process group of its own, which makes it ignore
    // Ctrl+C, and a shell inherits that.
    // SAFETY: no handler function; this only sets that flag of this process.
    unsafe { SetConsoleCtrlHandler(None, false) }?;

    let (input_end, input) = pipe()?;
    let (output, output_end) = pipe()?;
    // SAFETY: both pipe ends are open for the call, which duplicates them; the result is owned
    // by nothing else.
    let console = unsafe {
        Owned::new(CreatePseudoConsole(
            size,
            raw(&input_end),
            raw(&output_end),
            0,
        )?)
    };
    // Only the pseudoconsole may hold these ends, or the reader never sees the end.
    drop((input_end, output_end));

    let (process, pid, job) = start(&shell, o.cwd, &env, *console)?;
    let closed = Arc::new(AtomicBool::new(false));
    Ok(Opened {
        pty: Arc::new(ConPty {
            console: Mutex::new(Some(console)),
            closed: closed.clone(),
            process,
            shell: Program {
                pid,
                name: file_name(&shell.exe),
            },
            job,
        }),
        reader: Box::new(File::from(output)),
        writer: Box::new(Writer {
            pipe: File::from(input),
            closed,
        }),
    })
}

/// Starts the shell in the pseudoconsole and in a new Job object: its process, process id and
/// job. It starts suspended, so it is in the job before it can start anything.
fn start(
    shell: &Shell,
    cwd: &Path,
    env: &[u16],
    console: HPCON,
) -> io::Result<(OwnedHandle, u32, OwnedHandle)> {
    let job = new_job()?;
    // SAFETY: this attribute takes the pseudoconsole itself as its value; the caller keeps it
    // open for this call.
    let mut attributes = unsafe {
        AttributeList::new(
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            console.0 as *const _,
            size_of::<HPCON>(),
        )
    }?;
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // With the three handles left empty: without the flag the shell would get the standard
    // output of this process instead of the pseudoconsole.
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.lpAttributeList = attributes.list();

    let app = wide(shell.exe.as_os_str());
    let dir = wide(cwd.as_os_str());
    let args: Vec<_> = shell.args.iter().map(Into::into).collect();
    let mut cmd = command_line(&shell.exe, &args);
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: every pointer refers to a live, NUL-terminated buffer or initialised struct; the
    // attribute list in `si` lives in `attributes`.
    unsafe {
        CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
            Some(env.as_ptr().cast()),
            PCWSTR(dir.as_ptr()),
            &si.StartupInfo,
            &mut pi,
        )
    }
    .map_err(|e| io::Error::other(format!("cannot start {}: {e}", shell.exe.display())))?;
    // SAFETY: both handles are new and owned by nothing else.
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(pi.hProcess.0),
            OwnedHandle::from_raw_handle(pi.hThread.0),
        )
    };

    // SAFETY: all three handles are open.
    let running = unsafe { AssignProcessToJobObject(raw(&job), raw(&process)) }
        .map_err(io::Error::from)
        .and_then(|()| match unsafe { ResumeThread(raw(&thread)) } {
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    if let Err(e) = running {
        // SAFETY: the process handle is open and has every right.
        unsafe {
            let _ = TerminateProcess(raw(&process), 1);
            WaitForSingleObject(raw(&process), END_TIMEOUT.as_millis() as u32);
        }
        return Err(e);
    }
    Ok((process, pi.dwProcessId, job))
}

/// A Job object without limits: closing it ends nothing (window programs stay), and nothing can
/// leave it. Were programs allowed to, Git Bash would start every Windows program outside it.
fn new_job() -> io::Result<OwnedHandle> {
    // SAFETY: no attributes, no name; the handle is new and owned by nothing else.
    Ok(unsafe { OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0) })
}

/// The shell's environment block; `extra` wins over what the shell needs.
fn environment(shell: &Shell, extra: &[(&str, &OsStr)]) -> io::Result<Vec<u16>> {
    // Either would end the variable early and make what follows another one.
    let broken = |name: &str, value: &OsStr| {
        name.is_empty() || name.contains(['=', '\0']) || value.as_encoded_bytes().contains(&0)
    };
    if let Some((name, _)) = extra.iter().find(|(name, value)| broken(name, value)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not an environment variable: {name:?}"),
        ));
    }
    let own = shell
        .env
        .iter()
        .map(|&(name, value)| (name, OsStr::new(value)));
    let set: Vec<(&str, &OsStr)> = own.chain(extra.iter().copied()).collect();
    Ok(environment_block(&[], &set))
}

fn coord(cols: u16, rows: u16) -> io::Result<COORD> {
    check_size(cols, rows)?;
    Ok(COORD {
        X: cols as i16,
        Y: rows as i16,
    })
}

/// A new pipe, `(read, write)`, whose ends no child inherits.
fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    // SAFETY: both are out values.
    unsafe { CreatePipe(&mut read, &mut write, None, 0) }?;
    // SAFETY: both handles are new and owned by nothing else.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read.0),
            OwnedHandle::from_raw_handle(write.0),
        )
    })
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

struct ConPty {
    /// `None` once closed.
    console: Mutex<Option<Owned<HPCON>>>,
    closed: Arc<AtomicBool>,
    /// Kept open, so the shell's process id is not given to another process.
    process: OwnedHandle,
    shell: Program,
    job: OwnedHandle,
}

impl ConPty {
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        drop(self.console.lock().unwrap().take());
    }

    fn shell_runs(&self) -> bool {
        // SAFETY: the handle is open.
        unsafe { WaitForSingleObject(raw(&self.process), 0) != WAIT_OBJECT_0 }
    }

    /// The processes of the job without the shell, the window programs and what those started.
    fn running(&self) -> io::Result<Vec<Running>> {
        let mut pids = job_pids(&self.job)?;
        pids.retain(|&pid| pid != self.shell.pid);
        if pids.is_empty() {
            return Ok(Vec::new());
        }
        // Taken after the list: one that is not in it has exited since.
        let all = all_processes()?;
        let running = pids
            .into_iter()
            .filter(|&pid| is_alive(pid))
            .filter_map(|pid| {
                let (parent, name) = all.get(&pid)?.clone();
                Some(Running {
                    pid,
                    parent,
                    name,
                    started: process_started_at(pid),
                    window: image_path(pid).is_some_and(|p| is_window_program(&p)),
                    waits: false,
                })
            })
            .collect();
        Ok(sort_out(running))
    }

    /// Ends `program` if it is still in the job: its id may have gone to another process.
    fn terminate(&self, program: &Program) {
        let rights = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        let Some(process) = open_running(program.pid, rights) else {
            return;
        };
        let mut in_job = windows::core::BOOL::default();
        // SAFETY: both handles are open; `in_job` is an out value.
        let asked = unsafe { IsProcessInJob(process.0, Some(raw(&self.job)), &mut in_job) };
        if asked.is_ok() && in_job.as_bool() {
            // SAFETY: the handle is open with PROCESS_TERMINATE.
            let _ = unsafe { TerminateProcess(process.0, 1) };
        }
    }
}

impl Drop for ConPty {
    fn drop(&mut self) {
        self.close();
    }
}

impl Pty for ConPty {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let size = coord(cols, rows)?;
        let console = self.console.lock().unwrap();
        let console = console.as_ref().ok_or_else(closed)?;
        // SAFETY: the pseudoconsole is open while the lock is held.
        Ok(unsafe { ResizePseudoConsole(**console, size) }?)
    }

    fn programs(&self) -> io::Result<Vec<Program>> {
        Ok(programs_of(self.running()?, |r| !r.waits))
    }

    fn end(&self) -> io::Result<()> {
        self.close();
        let start = Instant::now();
        loop {
            let mut left = programs_of(self.running()?, |_| true);
            if self.shell_runs() {
                left.push(self.shell.clone());
            }
            if left.is_empty() {
                return Ok(());
            }
            let waited = start.elapsed();
            if waited >= END_TIMEOUT {
                return Err(still_running(&left));
            }
            if waited >= GRACE {
                left.iter().for_each(|p| self.terminate(p));
            }
            std::thread::sleep(POLL);
        }
    }

    fn wait(&self) -> io::Result<()> {
        // SAFETY: the handle is open for as long as `self`.
        match unsafe { WaitForSingleObject(raw(&self.process), INFINITE) } {
            WAIT_OBJECT_0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

struct Writer {
    pipe: File,
    closed: Arc<AtomicBool>,
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // The pseudoconsole takes a moment to go, and until then would still take the bytes.
        if self.closed.load(Ordering::SeqCst) {
            return Err(closed());
        }
        self.pipe.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The ids of the processes in the job.
fn job_pids(job: &OwnedHandle) -> io::Result<Vec<u32>> {
    let header = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList);
    let mut room = 64;
    loop {
        let mut buf = vec![0usize; header.div_ceil(size_of::<usize>()) + room];
        // SAFETY: `buf` is aligned for the struct this information class fills in, and its size
        // is passed.
        let read = unsafe {
            QueryInformationJobObject(
                Some(raw(job)),
                JobObjectBasicProcessIdList,
                buf.as_mut_ptr().cast(),
                size_of_val(buf.as_slice()) as u32,
                None,
            )
        };
        match read {
            Err(e) if e.code() == ERROR_MORE_DATA.to_hresult() => room *= 4,
            Err(e) => return Err(e.into()),
            Ok(()) => {
                let list = buf.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
                // SAFETY: the call filled in the struct, and that many ids after its header.
                let pids = unsafe {
                    std::slice::from_raw_parts(
                        (&raw const (*list).ProcessIdList).cast::<usize>(),
                        (*list).NumberOfProcessIdsInList as usize,
                    )
                };
                return Ok(pids.iter().map(|&pid| pid as u32).collect());
            }
        }
    }
}

/// Every process of the machine: its parent's id and the name of its executable, which are also
/// there for processes this one may not open.
fn all_processes() -> io::Result<HashMap<u32, (u32, String)>> {
    // SAFETY: a snapshot of all processes; the handle is new and owned by nothing else.
    let snapshot =
        unsafe { OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?.0) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut all = HashMap::new();
    // SAFETY: `entry` has its size set, as these calls require.
    let mut more = unsafe { Process32FirstW(raw(&snapshot), &mut entry) }.is_ok();
    while more {
        let name = entry.szExeFile.split(|&c| c == 0).next().unwrap_or(&[]);
        all.insert(
            entry.th32ProcessID,
            (entry.th32ParentProcessID, String::from_utf16_lossy(name)),
        );
        // SAFETY: as above.
        more = unsafe { Process32NextW(raw(&snapshot), &mut entry) }.is_ok();
    }
    Ok(all)
}

/// `None` for a process this one may not open.
fn image_path(pid: u32) -> Option<PathBuf> {
    let process = open_running(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    // The longest path Windows has.
    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    // SAFETY: the handle is open with the right this needs; `len` is the length of `buf`.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(
        &buf[..len as usize],
    )))
}

/// Whether the header of this executable says it is a window program (`/SUBSYSTEM:WINDOWS`).
fn is_window_program(exe: &Path) -> bool {
    const PE_OFFSET_AT: u64 = 0x3C;
    const SUBSYSTEM_AT: u64 = 0x5C;
    const WINDOW: u16 = 2;
    let subsystem = || -> io::Result<u16> {
        let mut file = File::open(exe)?;
        let mut offset = [0; 4];
        file.seek(SeekFrom::Start(PE_OFFSET_AT))?;
        file.read_exact(&mut offset)?;
        let mut subsystem = [0; 2];
        file.seek(SeekFrom::Start(
            u64::from(u32::from_le_bytes(offset)) + SUBSYSTEM_AT,
        ))?;
        file.read_exact(&mut subsystem)?;
        Ok(u16::from_le_bytes(subsystem))
    };
    subsystem().is_ok_and(|s| s == WINDOW)
}

/// A process of the job.
#[derive(Debug, Clone)]
struct Running {
    pid: u32,
    parent: u32,
    name: String,
    /// `None` for a process this one may not open.
    started: Option<u64>,
    window: bool,
    /// Whether it only waits for a Windows program Git Bash started; see [`sort_out`].
    waits: bool,
}

impl Running {
    /// Whether this one started `child`: the id of a parent that has exited may have gone to a
    /// process started after the child.
    fn started(&self, child: &Running) -> bool {
        self.pid == child.parent
            && self
                .started
                .zip(child.started)
                .is_none_or(|(parent, child)| parent <= child)
    }

    fn is_bash(&self) -> bool {
        self.name.eq_ignore_ascii_case("bash.exe")
    }
}

/// Leaves out the window programs and everything they started, and marks the processes that
/// only wait: for each Windows program Git Bash starts, a `bash.exe` waits as its parent. A bash
/// the user works in starts its programs through such a one, so it has a `bash.exe` as a child.
fn sort_out(running: Vec<Running>) -> Vec<Running> {
    let of_a_window = |r: &Running| {
        std::iter::successors(Some(r), |r| running.iter().find(|p| p.started(r)))
            // Ids used again could make a circle.
            .take(running.len())
            .any(|r| r.window)
    };
    let waits = |r: &Running| {
        let mut children = running.iter().filter(|c| r.started(c)).peekable();
        r.is_bash() && children.peek().is_some() && children.all(|c| !c.is_bash())
    };
    running
        .iter()
        .filter(|r| !of_a_window(r))
        .map(|r| Running {
            waits: waits(r),
            ..r.clone()
        })
        .collect()
}

fn programs_of(running: Vec<Running>, keep: impl Fn(&Running) -> bool) -> Vec<Program> {
    running
        .into_iter()
        .filter(keep)
        .map(|r| Program {
            pid: r.pid,
            name: r.name,
        })
        .collect()
}
