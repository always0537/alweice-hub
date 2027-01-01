use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, OpenOptions, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use crate::common::replace_file;
use crate::paths::Style;

pub(crate) const HOME_VAR: &str = "HOME";

pub(crate) const PATH_STYLE: Style = Style::Unix;

pub(crate) fn same_variable(a: &str, b: &str) -> bool {
    a == b
}

pub(crate) fn has_hidden_attribute(_meta: &fs::Metadata) -> bool {
    false
}

pub(crate) fn fs_roots() -> Vec<std::path::PathBuf> {
    vec![std::path::PathBuf::from("/")]
}

pub(crate) fn release_asset_name(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("alweice-hub-x86_64-unknown-linux-musl"),
        "aarch64" => Some("alweice-hub-aarch64-unknown-linux-musl"),
        _ => None,
    }
}

pub(crate) fn make_executable(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, Permissions::from_mode(0o755))
}

/// A file in use by another process does not refuse a rename or a copy here.
pub(crate) fn is_file_in_use(_error: &io::Error) -> bool {
    false
}

/// Called through `syscall`: the musl the releases link against has no wrapper for it.
fn renameat2_no_replace(from: &CStr, to: &CStr) -> io::Result<()> {
    // SAFETY: both paths are valid NUL-terminated strings that outlive the call.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    rename_no_replace_with(from, to, renameat2_no_replace)
}

pub(crate) fn unix_mode(meta: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

pub(crate) fn copy_link(link: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(link)?, to)
}

pub(crate) fn set_unix_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, Permissions::from_mode(mode))
}

pub(crate) fn create_new_with_mode(path: &Path, mode: u32) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::File::options()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

/// Opened for reading, which a folder allows: the owner may set the times through any
/// descriptor.
pub(crate) fn set_modified(path: &Path, time: std::time::SystemTime) -> io::Result<()> {
    fs::File::open(path)?.set_modified(time)
}

pub(crate) fn make_link(target: &str, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path holds a NUL byte"))
}

fn rename_no_replace_with(
    from: &Path,
    to: &Path,
    renameat2: impl Fn(&CStr, &CStr) -> io::Result<()>,
) -> io::Result<()> {
    let (c_from, c_to) = (c_path(from)?, c_path(to)?);
    match renameat2(&c_from, &c_to) {
        Err(e) if is_unsupported(&e) => {}
        done => return done,
    }
    if fs::symlink_metadata(from)?.is_dir() {
        return check_then_rename(from, to);
    }
    // A hard link fails when `to` exists, so the file never replaces anything.
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from),
        Err(e) if e.raw_os_error() == Some(libc::EPERM) || is_unsupported(&e) => {
            check_then_rename(from, to)
        }
        Err(e) => Err(e),
    }
}

fn is_unsupported(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)
    )
}

/// For file systems with neither `RENAME_NOREPLACE` nor hard links: something created at `to`
/// between the check and the rename is replaced.
fn check_then_rename(from: &Path, to: &Path) -> io::Result<()> {
    match fs::symlink_metadata(to) {
        Ok(_) => Err(io::Error::from(io::ErrorKind::AlreadyExists)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::rename(from, to),
        Err(e) => Err(e),
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(feature = "process")]
pub(crate) const SCRIPT_STARTER: &str = "sh";

#[cfg(feature = "process")]
pub(crate) fn can_be_started(program: &Path) -> bool {
    is_executable_file(program)
}

pub(crate) fn find_executable(name: &str, path_env: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_env)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| is_executable_file(p))
}

pub(crate) fn version_command(path: &Path) -> Option<Command> {
    let mut cmd = Command::new(path);
    cmd.arg("--version");
    Some(cmd)
}

pub(crate) fn prepare_group(cmd: &mut Command) {
    cmd.process_group(0);
}

pub(crate) const HOST_OS: crate::HostOs = crate::HostOs::Linux;

pub(crate) fn system_openssh_dir() -> Option<PathBuf> {
    None
}

/// `PR_SET_PDEATHSIG`: the child is killed when the thread that starts it ends.
#[cfg(feature = "process")]
pub(crate) fn tie_to_parent(cmd: &mut Command) {
    // SAFETY: getpid(2) is always safe.
    let parent = unsafe { libc::getpid() };
    // SAFETY: the closure runs in the forked child before exec and only makes async-signal-safe
    // system calls (prctl, getppid), allocating nothing.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            // The parent may have gone between fork and prctl; the signal would then never come.
            if libc::getppid() != parent {
                return Err(io::Error::other("the parent has exited"));
            }
            Ok(())
        });
    }
}

pub(crate) struct ProcessGroup(libc::pid_t);

impl ProcessGroup {
    pub(crate) fn attach(child: &Child) -> io::Result<ProcessGroup> {
        libc::pid_t::try_from(child.id())
            .map(ProcessGroup)
            .map_err(io::Error::other)
    }

    #[cfg(feature = "process")]
    pub(crate) fn attach_tokio(child: &tokio::process::Child) -> io::Result<ProcessGroup> {
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("the child has already exited"))?;
        libc::pid_t::try_from(pid)
            .map(ProcessGroup)
            .map_err(io::Error::other)
    }

    pub(crate) fn kill(&self) {
        // SAFETY: plain kill(2) on the group the child leads; a group that is gone is ESRCH.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }

    #[cfg(feature = "process")]
    pub(crate) fn release(self) {}
}

/// Does not reap the child: a zombie's pid (also its group's id) is not given to another
/// process, so killing the group afterwards cannot hit someone else.
pub(crate) fn has_exited(child: &mut Child) -> io::Result<bool> {
    let pid = libc::id_t::from(child.id());
    // SAFETY: a zeroed siginfo_t is valid; waitid fills it in, or leaves si_pid 0 with WNOHANG
    // when the child is still running.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    if unsafe { libc::waitid(libc::P_PID, pid, &mut info, options) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: reading the pid field waitid filled in (or left 0).
    Ok(unsafe { info.si_pid() } != 0)
}

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

pub(crate) fn create_trash_dir(path: &Path) -> io::Result<()> {
    create_private_dir(path)
}

pub(crate) fn volume_of(path: &Path) -> io::Result<crate::Volume> {
    use std::os::unix::fs::MetadataExt;
    let path = fs::canonicalize(path)?;
    let dev = fs::metadata(&path)?.dev();
    let mut root = path.as_path();
    while let Some(parent) = root.parent() {
        if fs::metadata(parent)?.dev() != dev {
            break;
        }
        root = parent;
    }
    Ok(crate::Volume {
        id: dev.to_string(),
        root: root.to_path_buf(),
    })
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_file(path, bytes, |tmp| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)?;
        // The umask can only take bits away; set it exactly anyway, before anything is written.
        file.set_permissions(Permissions::from_mode(0o600))?;
        Ok(file)
    })
}

pub(crate) fn wait_for_shutdown() -> crate::ShutdownFuture {
    use tokio::signal::unix::{SignalKind, signal};
    // Listen now, not when the future is first polled: a signal in between would end the
    // process without a clean stop.
    let signals =
        signal(SignalKind::interrupt()).and_then(|int| Ok((int, signal(SignalKind::terminate())?)));
    Box::pin(async move {
        let (mut int, mut term) = signals?;
        tokio::select! {
            _ = int.recv() => {}
            _ = term.recv() => {}
        }
        Ok(())
    })
}

#[cfg(any(test, feature = "fake"))]
pub(crate) mod check {
    use super::*;

    fn mode_problem(path: &Path, want: u32) -> io::Result<Option<String>> {
        let mode = fs::metadata(path)?.permissions().mode() & 0o777;
        Ok((mode != want).then(|| format!("mode {mode:o}, want {want:o}")))
    }

    pub(crate) fn private_file_problem(path: &Path) -> io::Result<Option<String>> {
        mode_problem(path, 0o600)
    }

    pub(crate) fn private_dir_problem(path: &Path) -> io::Result<Option<String>> {
        mode_problem(path, 0o700)
    }

    pub(crate) fn trash_dir_problem(path: &Path) -> io::Result<Option<String>> {
        mode_problem(path, 0o700)
    }

    pub(crate) fn interrupt(pid: u32) -> io::Result<bool> {
        let status = std::process::Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .status()?;
        if status.success() {
            Ok(true)
        } else {
            Err(io::Error::other(format!("kill -INT {pid}: {status}")))
        }
    }

    pub(crate) fn write_fake_cli(dir: &Path, name: &str, output: &str) -> io::Result<PathBuf> {
        let path = dir.join(name);
        write_script(&path, &format!("#!/bin/sh\necho '{output}'\n"))?;
        Ok(path)
    }

    pub(crate) fn write_failing_cli(
        dir: &Path,
        name: &str,
        stderr: &str,
        exit_code: i32,
    ) -> io::Result<PathBuf> {
        let path = dir.join(name);
        write_script(
            &path,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' {} >&2\nexit {exit_code}\n",
                sh_quote(stderr)
            ),
        )?;
        Ok(path)
    }

    /// Written by a separate process: Linux refuses to run a file some process has open for writing
    /// (ETXTBSY), and a child another test thread starts meanwhile would inherit this handle.
    pub(super) fn write_script(path: &Path, text: &str) -> io::Result<()> {
        use std::io::Write;
        use std::process::Stdio;
        let mut child = Command::new("/bin/sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let written = stdin.write_all(text.as_bytes());
        drop(stdin);
        let status = child.wait()?;
        written?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "writing {}: {status}",
                path.display()
            )))
        }
    }

    fn sh_quote(text: &str) -> String {
        format!("'{}'", text.replace('\'', r"'\''"))
    }

    fn sh_reply(line: &str) -> String {
        use crate::testing::Part;
        let parts: String = crate::testing::template(line)
            .into_iter()
            .map(|part| match part {
                Part::Text(text) => sh_quote(text),
                Part::Field(key) => format!("\"$(field \"$line\" {})\"", sh_quote(key)),
            })
            .collect();
        if parts.is_empty() {
            "''".to_string()
        } else {
            parts
        }
    }

    fn sh_print(
        script: &crate::testing::CliScript,
        line: &str,
        word: &str,
        to: &str,
    ) -> io::Result<String> {
        let mut sh = String::new();
        for file in script.waits_of(line) {
            let file = file
                .to_str()
                .ok_or_else(|| io::Error::other("a file to wait for is not valid UTF-8"))?;
            sh.push_str(&format!("wait_for {}\n", sh_quote(file)));
        }
        sh.push_str(&format!("printf '%s\\n' {word}{to}\n"));
        Ok(sh)
    }

    pub(crate) fn write_recording_cli(
        dir: &Path,
        name: &str,
        script: &crate::testing::CliScript,
        wait_limit: std::time::Duration,
    ) -> io::Result<PathBuf> {
        let cli = dir.join(name);
        let rec = crate::testing::recording_path(&cli);
        let rec = rec
            .to_str()
            .ok_or_else(|| io::Error::other("the folder is not valid UTF-8"))?;
        let mut sh = String::from("#!/bin/sh\n");
        sh.push_str(&format!("rec={}\n", sh_quote(rec)));
        sh.push_str(SH_FIELD);
        sh.push_str(&format!(
            "wait_for() {{\n  tries={}\n  until [ -e \"$1\" ]; do\n    \
             [ \"$tries\" -gt 0 ] || exit {}\n    tries=$((tries - 1))\n    sleep 0.1\n  \
             done\n}}\n",
            wait_limit.as_millis() / 100,
            crate::testing::WAIT_FAILED,
        ));
        sh.push_str(SH_RECORD);
        if script.grandchild {
            // A background job of a shell without job control stays in its process group.
            sh.push_str("sleep 60 </dev/null >/dev/null 2>&1 &\n");
            sh.push_str("printf 'grandchild\\000%s\\000' \"$!\" >> \"$rec\"\n");
        }
        for line in &script.stdout {
            sh.push_str(&sh_print(script, line, &sh_quote(line), "")?);
        }
        if !script.prompt.is_empty() {
            sh.push_str(&format!("printf '%s' {}\n", sh_quote(&script.prompt)));
        }
        for line in &script.stderr {
            sh.push_str(&sh_print(script, line, &sh_quote(line), " >&2")?);
        }
        sh.push_str("while IFS= read -r line || [ -n \"$line\" ]; do\n");
        sh.push_str("  printf 'stdin\\000%s\\000' \"$line\" >> \"$rec\"\n");
        for (rules, to) in [(&script.replies, ""), (&script.err_replies, " >&2")] {
            sh.push_str("  case \"$line\" in\n");
            for (needle, lines) in rules {
                sh.push_str(&format!("    *{}*)\n", sh_quote(needle)));
                for line in lines {
                    sh.push_str(&sh_print(script, line, &sh_reply(line), to)?);
                }
                sh.push_str("      ;;\n");
            }
            sh.push_str("  esac\n");
        }
        sh.push_str("  case \"$line\" in\n");
        for (needle, code) in &script.exits {
            sh.push_str(&format!("    *{}*) exit {code} ;;\n", sh_quote(needle)));
        }
        sh.push_str("  esac\n");
        sh.push_str("  line=\ndone\n");
        if script.stay_after_eof {
            sh.push_str("sleep 60\n");
        }
        sh.push_str(&format!("exit {}\n", script.exit_code));
        write_script(&cli, &sh)?;
        Ok(cli)
    }

    pub(crate) fn write_state_cli(
        dir: &Path,
        name: &str,
        rules: &[crate::testing::StateRule],
    ) -> io::Result<PathBuf> {
        use crate::testing::{NO_RULE, When, script_path};
        let cli = dir.join(name);
        let rec = crate::testing::recording_path(&cli);
        let mut sh = format!(
            "#!/bin/sh\nbase={}\nn=1\nwhile [ -e \"$base.$n\" ]; do n=$((n + 1)); done\n\
             rec=\"$base.$n\"\n",
            sh_quote(script_path(&rec)?)
        );
        sh.push_str(SH_FIELD);
        sh.push_str("has() { case \"$1\" in *\"$2\"*) return 0 ;; esac; return 1; }\n");
        sh.push_str(SH_RECORD);
        let mut on_args = String::new();
        let mut on_line = String::new();
        for rule in rules {
            let mut tests = Vec::new();
            for path in &rule.exists {
                tests.push(format!("[ -e {} ]", sh_quote(script_path(path)?)));
            }
            for path in &rule.missing {
                tests.push(format!("[ ! -e {} ]", sh_quote(script_path(path)?)));
            }
            match &rule.when {
                When::Args(args) => {
                    tests.push(format!("[ $# -eq {} ]", args.len()));
                    for (i, arg) in args.iter().enumerate() {
                        tests.push(format!("[ \"${{{}}}\" = {} ]", i + 1, sh_quote(arg)));
                    }
                    on_args.push_str(&format!(
                        "if {}; then\n{}",
                        tests.join(" && "),
                        sh_changes(&rule.changes)?
                    ));
                    for (text, to) in [(&rule.stdout, ""), (&rule.stderr, " >&2")] {
                        on_args.push_str(&format!("printf '%s' {}{to}\n", sh_quote(text)));
                    }
                    if rule.reads_stdin {
                        on_args.push_str("read_lines\n");
                    }
                    if rule.hangs {
                        on_args.push_str("sleep 60\n");
                    }
                    on_args.push_str(&format!("exit {}\nfi\n", rule.exit_code));
                }
                When::Line(parts) => {
                    for part in parts {
                        tests.push(format!("has \"$line\" {}", sh_quote(part)));
                    }
                    tests.push(":".to_string());
                    on_line.push_str(&format!(
                        "if {}; then\n{}",
                        tests.join(" && "),
                        sh_changes(&rule.changes)?
                    ));
                    for (text, to) in [(&rule.stdout, ""), (&rule.stderr, " >&2")] {
                        on_line.push_str(&format!("printf '%s' {}{to}\n", sh_reply(text)));
                    }
                    if rule.hangs {
                        on_line.push_str("sleep 60\n");
                    }
                    on_line.push_str("continue\nfi\n");
                }
            }
        }
        sh.push_str(&format!(
            "read_lines() {{\nwhile IFS= read -r line || [ -n \"$line\" ]; do\n\
             printf 'stdin\\000%s\\000' \"$line\" >> \"$rec\"\n{on_line}line=\ndone\n}}\n{on_args}\
             echo 'no rule for these arguments' >&2\nexit {NO_RULE}\n"
        ));
        write_script(&cli, &sh)?;
        Ok(cli)
    }

    fn sh_changes(changes: &[crate::testing::Change]) -> io::Result<String> {
        use crate::testing::{Change, script_path};
        let mut sh = String::new();
        for change in changes {
            let (Change::Write(at, _) | Change::Remove(at) | Change::Copy { to: at, .. }) = change;
            let at = sh_quote(script_path(at)?);
            sh.push_str(&match change {
                Change::Write(_, text) => format!(
                    "mkdir -p \"$(dirname {at})\"\nprintf '%s' {} > {at}\n",
                    sh_quote(text)
                ),
                Change::Remove(_) => format!("rm -rf {at}\n"),
                Change::Copy { from, .. } => format!(
                    "rm -rf {at}\nmkdir -p \"$(dirname {at})\"\ncp -R {} {at}\n",
                    sh_quote(script_path(from)?)
                ),
            });
        }
        Ok(sh)
    }

    const SH_RECORD: &str = r#"{
  for a in "$@"; do printf 'arg\000%s\000' "$a"; done
  printf 'cwd\000%s\000' "$(pwd)"
  printf 'pid\000%s\000' "$$"
  printf 'env\000'
  env -0
  printf 'endenv\000'
} > "$rec"
"#;

    const SH_FIELD: &str = r#"field() {
  printf '%s\n' "$1" | awk -v key="$2" '
function value(s, i, n,   j, c, tok) {
  if (substr(s, i, 1) == "\"") {
    j = i + 1
    while (j <= n) {
      c = substr(s, j, 1)
      if (c == "\\") return "null"
      if (c == "\"") return substr(s, i, j - i + 1)
      j++
    }
    return "null"
  }
  tok = ""
  while (i <= n && index("-0123456789", substr(s, i, 1)) > 0) { tok = tok substr(s, i, 1); i++ }
  if (i <= n && index(", \t\r}", substr(s, i, 1)) == 0) return "null"
  if (tok ~ /^-?[0-9]+$/) return tok
  return "null"
}
{
  s = $0; n = length(s); i = 1; depth = 0
  while (i <= n && index(" \t", substr(s, i, 1)) > 0) i++
  if (substr(s, i, 1) != "{") { print "null"; exit }
  while (i <= n) {
    c = substr(s, i, 1)
    if (c == "\"") {
      j = i + 1; plain = 1
      while (j <= n) {
        c = substr(s, j, 1)
        if (c == "\\") { plain = 0; j += 2; continue }
        if (c == "\"") break
        j++
      }
      str = substr(s, i + 1, j - i - 1)
      i = j + 1
      if (depth == 1 && plain && str == key) {
        while (i <= n && index(" \t", substr(s, i, 1)) > 0) i++
        if (substr(s, i, 1) == ":") {
          i++
          while (i <= n && index(" \t", substr(s, i, 1)) > 0) i++
          print value(s, i, n); exit
        }
      }
      continue
    }
    if (c == "{" || c == "[") depth++
    else if (c == "}" || c == "]") depth--
    i++
  }
  print "null"
}'
}
"#;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::tmp_leftovers;

    fn no_renameat2(_: &CStr, _: &CStr) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EINVAL))
    }

    #[test]
    fn without_renameat2_a_file_is_linked_then_unlinked() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&from, b"one").unwrap();
        rename_no_replace_with(&from, &to, no_renameat2).unwrap();
        assert!(!from.exists());
        assert_eq!(fs::read(&to).unwrap(), b"one");
    }

    #[test]
    fn without_renameat2_a_folder_is_checked_then_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir(&from).unwrap();
        fs::write(from.join("x"), b"one").unwrap();
        rename_no_replace_with(&from, &to, no_renameat2).unwrap();
        assert!(!from.exists());
        assert_eq!(fs::read(to.join("x")).unwrap(), b"one");
    }

    #[test]
    fn without_renameat2_nothing_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        for from_is_dir in [false, true] {
            for to_is_dir in [false, true] {
                let from = dir.path().join(format!("from-{from_is_dir}-{to_is_dir}"));
                let to = dir.path().join(format!("to-{from_is_dir}-{to_is_dir}"));
                if from_is_dir {
                    fs::create_dir(&from).unwrap();
                    fs::write(from.join("in"), b"from").unwrap();
                } else {
                    fs::write(&from, b"from").unwrap();
                }
                if to_is_dir {
                    fs::create_dir(&to).unwrap();
                    fs::write(to.join("in"), b"to").unwrap();
                } else {
                    fs::write(&to, b"to").unwrap();
                }
                let err = rename_no_replace_with(&from, &to, no_renameat2).unwrap_err();
                assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
                let read = |p: &Path, is_dir: bool| {
                    fs::read(if is_dir {
                        p.join("in")
                    } else {
                        p.to_path_buf()
                    })
                    .unwrap()
                };
                assert_eq!(read(&from, from_is_dir), b"from");
                assert_eq!(read(&to, to_is_dir), b"to");
            }
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn new_dir_is_0700() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        create_private_dir(&sub).unwrap();
        assert_eq!(mode(&sub), 0o700);
    }

    #[test]
    fn existing_dir_is_reset_to_0700() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        fs::create_dir(&sub).unwrap();
        fs::set_permissions(&sub, Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&sub).unwrap();
        assert_eq!(mode(&sub), 0o700);
    }

    #[test]
    fn trash_dir_is_0700_and_stays_so() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("a").join(".alweice-trash-12345678");
        create_trash_dir(&trash).unwrap();
        assert_eq!(crate::testing::trash_dir_problem(&trash).unwrap(), None);
        fs::set_permissions(&trash, Permissions::from_mode(0o755)).unwrap();
        assert!(crate::testing::trash_dir_problem(&trash).unwrap().is_some());
        create_trash_dir(&trash).unwrap();
        assert_eq!(crate::testing::trash_dir_problem(&trash).unwrap(), None);
    }

    use std::time::{Duration, Instant};

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        check::write_script(&p, &format!("#!/bin/sh\n{body}\n")).unwrap();
        p
    }

    #[test]
    fn release_asset_name_matches_the_release() {
        let expected = if cfg!(target_arch = "x86_64") {
            Some("alweice-hub-x86_64-unknown-linux-musl")
        } else if cfg!(target_arch = "aarch64") {
            Some("alweice-hub-aarch64-unknown-linux-musl")
        } else {
            None
        };
        assert_eq!(crate::release_asset_name(), expected);
    }

    #[test]
    fn make_executable_sets_the_execute_bits() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("tool");
        fs::write(&f, b"contents").unwrap();
        fs::set_permissions(&f, Permissions::from_mode(0o600)).unwrap();
        crate::make_executable(&f).unwrap();
        assert_eq!(mode(&f), 0o755);
        assert_eq!(fs::read(&f).unwrap(), b"contents");
    }

    #[test]
    fn no_error_is_a_file_in_use() {
        // 32 is EPIPE here, not a sharing violation.
        assert!(!crate::is_file_in_use(&io::Error::from_raw_os_error(32)));
        assert!(!crate::is_file_in_use(&io::Error::from(
            io::ErrorKind::PermissionDenied
        )));
    }

    #[test]
    fn finds_executables_on_the_path() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        script(b.path(), "foo", "echo 1");
        fs::write(a.path().join("foo"), b"not executable").unwrap();
        fs::create_dir(a.path().join("bar")).unwrap();
        let path = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(
            crate::find_executable("foo", Some(&path)),
            Some(b.path().join("foo"))
        );
        assert_eq!(crate::find_executable("bar", Some(&path)), None);
        assert_eq!(crate::find_executable("baz", Some(&path)), None);
        assert_eq!(crate::find_executable("foo", None), None);
    }

    #[test]
    fn version_is_the_first_line() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("with space");
        fs::create_dir(&sub).unwrap();
        let p = script(&sub, "foo", "echo '  2.1.3 (Foo) '; echo second");
        assert_eq!(
            crate::run_version(&p, Duration::from_secs(5)).as_deref(),
            Some("2.1.3 (Foo)")
        );
    }

    #[test]
    fn failing_or_silent_programs_have_no_version() {
        let dir = tempfile::tempdir().unwrap();
        let fail = script(dir.path(), "fail", "echo 1.0; exit 3");
        assert_eq!(crate::run_version(&fail, Duration::from_secs(5)), None);
        let silent = script(dir.path(), "silent", "echo '   '; echo 2.0 >&2");
        assert_eq!(crate::run_version(&silent, Duration::from_secs(5)), None);
        assert_eq!(
            crate::run_version(&dir.path().join("missing"), Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn a_program_that_never_ends_is_killed_at_the_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let slow = script(dir.path(), "slow", "sleep 30");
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
        let p = script(dir.path(), "bg", "echo 3.4.5; sleep 30 &");
        let started = Instant::now();
        assert_eq!(
            crate::run_version(&p, Duration::from_secs(20)).as_deref(),
            Some("3.4.5")
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn normalizes_linux_paths() {
        let home = Path::new("/home/x");
        assert_eq!(
            crate::normalize_dir("~/./.claude/", home).unwrap(),
            PathBuf::from("/home/x/.claude")
        );
        assert_eq!(
            crate::normalize_dir("a/../b", home),
            Err(crate::NotAbsolute)
        );
        assert_ne!(
            crate::dir_key(Path::new("/home/X")),
            crate::dir_key(Path::new("/home/x"))
        );
    }

    #[test]
    fn file_is_0600() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        write_private_file(&f, b"secret").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"secret");
        assert_eq!(mode(&f), 0o600);
    }

    #[test]
    fn overwriting_keeps_0600() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        fs::write(&f, b"old").unwrap();
        fs::set_permissions(&f, Permissions::from_mode(0o644)).unwrap();
        write_private_file(&f, b"new").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"new");
        assert_eq!(mode(&f), 0o600);
        write_private_file(&f, b"newer").unwrap();
        assert_eq!(mode(&f), 0o600);
        assert!(tmp_leftovers(dir.path()).is_empty());
    }

    #[test]
    fn set_unix_mode_sets_the_bits() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("f");
        fs::write(&f, b"x").unwrap();
        crate::set_unix_mode(&f, 0o751).unwrap();
        assert_eq!(mode(&f), 0o751);
        let d = dir.path().join("d");
        fs::create_dir(&d).unwrap();
        crate::set_unix_mode(&d, 0o700).unwrap();
        assert_eq!(mode(&d), 0o700);
    }

    #[test]
    fn set_modified_sets_the_time_of_a_file_and_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("f");
        fs::write(&f, b"x").unwrap();
        let d = dir.path().join("d");
        fs::create_dir(&d).unwrap();
        for (path, ms) in [(&f, 1_766_205_600_123i64), (&d, -86_400_000)] {
            crate::set_modified(path, ms).unwrap();
            let got = fs::metadata(path).unwrap().modified().unwrap();
            let want = if ms >= 0 {
                std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms as u64)
            } else {
                std::time::UNIX_EPOCH - std::time::Duration::from_millis(ms.unsigned_abs())
            };
            assert_eq!(got, want);
        }
    }

    #[test]
    fn make_link_holds_the_target_word_for_word() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("l");
        crate::make_link("/nonexistent/x", &at).unwrap();
        assert_eq!(fs::read_link(&at).unwrap(), Path::new("/nonexistent/x"));
        let e = crate::make_link("other", &at).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_link(&at).unwrap(), Path::new("/nonexistent/x"));
    }

    #[test]
    fn copies_links_to_a_file_a_folder_and_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file.txt");
        fs::write(&file, b"text").unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("in.txt"), b"in").unwrap();
        let missing = dir.path().join("missing");
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();

        for (name, target) in [
            ("to-file", &file),
            ("to-folder", &folder),
            ("to-missing", &missing),
        ] {
            let link = dir.path().join(name);
            std::os::unix::fs::symlink(target, &link).unwrap();
            let copy = out.join(name);
            crate::copy_link(&link, &copy).unwrap();
            assert!(fs::symlink_metadata(&copy).unwrap().is_symlink(), "{name}");
            assert_eq!(fs::read_link(&copy).unwrap(), fs::read_link(&link).unwrap());
        }
        assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn a_taken_name_is_already_exists() {
        use std::io::ErrorKind;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink("anywhere", &link).unwrap();
        let taken = dir.path().join("taken");
        fs::write(&taken, b"mine").unwrap();
        let e = crate::copy_link(&link, &taken).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&taken).unwrap(), b"mine");
    }

    #[test]
    fn linux_marks_nothing_hidden() {
        let dir = tempfile::tempdir().unwrap();
        for name in [".dot", "plain"] {
            let path = dir.path().join(name);
            fs::write(&path, b"x").unwrap();
            assert!(!crate::has_hidden_attribute(
                &fs::symlink_metadata(&path).unwrap()
            ));
        }
        assert!(!crate::has_hidden_attribute(
            &fs::symlink_metadata(dir.path()).unwrap()
        ));
    }

    #[test]
    fn a_link_is_refused_and_its_folder_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let theirs = dir.path().join("theirs");
        fs::create_dir(&theirs).unwrap();
        fs::set_permissions(&theirs, fs::Permissions::from_mode(0o777)).unwrap();
        let trash = dir.path().join(".alweice-trash-12345678");
        std::os::unix::fs::symlink(&theirs, &trash).unwrap();
        assert!(crate::create_trash_dir(&trash).is_err());
        let mode = fs::metadata(&theirs).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o777);
    }

    #[test]
    fn reads_the_permission_bits() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, b"a").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(crate::unix_mode(&fs::metadata(&file).unwrap()), Some(0o640));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o4755)).unwrap();
        assert_eq!(
            crate::unix_mode(&fs::metadata(&file).unwrap()),
            Some(0o4755)
        );
    }

    #[test]
    fn linux_root_of_the_file_system_is_slash_or_a_mount_point() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let volume = crate::volume_of(dir.path()).unwrap();
        let dev = fs::metadata(dir.path()).unwrap().dev();
        assert_eq!(volume.id, dev.to_string());
        assert_eq!(fs::metadata(&volume.root).unwrap().dev(), dev);
        if let Some(parent) = volume.root.parent() {
            assert_ne!(fs::metadata(parent).unwrap().dev(), dev);
        }
    }

    #[test]
    fn renames_a_link_to_a_folder_not_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        let (from, to) = (dir.path().join("link"), dir.path().join("renamed"));
        std::os::unix::fs::symlink(&target, &from).unwrap();
        crate::rename_no_replace(&from, &to).unwrap();
        assert!(fs::symlink_metadata(&from).is_err());
        assert!(fs::symlink_metadata(&to).unwrap().is_symlink());
        assert_eq!(fs::read_link(&to).unwrap(), target);
        assert!(target.is_dir());
    }
}
