use std::io::Read;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const IMAGE_ENV: &str = "HUB_TEST_SSHD_IMAGE";
pub const EXE_ENV: &str = "HUB_TEST_SSHD_EXE";
pub const PASSWORD: &str = "alweice-test-Pw1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    Key,
    Password,
    Root,
}

impl Account {
    fn name(self) -> &'static str {
        match self {
            Account::Key => "keyuser",
            Account::Password => "pwuser",
            Account::Root => "root",
        }
    }

    fn home(self) -> &'static str {
        match self {
            Account::Key => "/home/keyuser",
            Account::Password => "/home/pwuser",
            Account::Root => "/root",
        }
    }
}

pub fn hub_exe() -> PathBuf {
    let test_exe = std::env::current_exe().expect("the test executable");
    // Cargo's newer build folder layout puts tests in `<profile>/build/<package>/<hash>/out/`.
    let profile = test_exe
        .ancestors()
        .find(|dir| dir.ends_with("deps") || dir.ends_with("build"))
        .and_then(Path::parent)
        .unwrap_or_else(|| panic!("no target folder above {}", test_exe.display()));
    let exe = profile.join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX));
    assert!(
        exe.is_file(),
        "{} is missing; build it first: cargo build -p hub-cli --features test-hooks",
        exe.display()
    );
    exe
}

fn docker(args: &[&str]) -> Output {
    Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("cannot run docker {args:?}: {e}"))
}

fn docker_ok(args: &[&str]) -> String {
    let out = docker(args);
    assert!(
        out.status.success(),
        "docker {args:?} failed ({}): {}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Docker's port proxy accepts connections before sshd runs, so the banner is what counts.
fn banner_on(port: u16) -> bool {
    let Ok(mut stream) =
        TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2))
    else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = [0u8; 64];
    let mut got = Vec::new();
    while got.len() < 8 {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    got.starts_with(b"SSH-2.0-")
}

fn wait_for_banner(port: u16, within: Duration) {
    let deadline = Instant::now() + within;
    while !banner_on(port) {
        assert!(
            Instant::now() < deadline,
            "sshd does not answer on 127.0.0.1:{port}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub struct Sshd {
    id: String,
    port: u16,
    client_key: PathBuf,
    _key_dir: tempfile::TempDir,
}

static INSTALLS: AtomicUsize = AtomicUsize::new(0);

impl Sshd {
    pub fn start() -> Option<Sshd> {
        let image = std::env::var(IMAGE_ENV).unwrap_or_default();
        if image.is_empty() {
            eprintln!("skipped: {IMAGE_ENV} is not set");
            return None;
        }
        let key_dir = tempfile::tempdir().expect("a folder for the client key");
        let client_key = key_dir.path().join("client");
        let keygen = crate::find::find_program(
            "ssh-keygen",
            hub_platform::system_openssh_dir().as_deref(),
            std::env::var_os("PATH").as_deref(),
        )
        .expect("ssh-keygen");
        let out = Command::new(keygen)
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "hub-test", "-f"])
            .arg(&client_key)
            .stdin(Stdio::null())
            .output()
            .expect("run ssh-keygen");
        assert!(
            out.status.success(),
            "ssh-keygen: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let id = docker_ok(&[
            "run",
            "-d",
            "--rm",
            // For `ip link`: see `disconnect_network`.
            "--cap-add",
            "NET_ADMIN",
            "-p",
            "127.0.0.1::22",
            "--add-host",
            "host.docker.internal:host-gateway",
            &image,
        ])
        .trim()
        .to_string();
        let mut sshd = Sshd {
            id,
            port: 0,
            client_key,
            _key_dir: key_dir,
        };
        let mapping = docker_ok(&["port", &sshd.id, "22/tcp"]);
        sshd.port = mapping
            .lines()
            .find_map(|line| line.trim().rsplit_once(':')?.1.parse().ok())
            .unwrap_or_else(|| panic!("no port for 22 in {mapping:?}"));
        let public = std::fs::read_to_string(sshd.client_key.with_extension("pub"))
            .expect("the client public key");
        sshd.root_sh(
            "set -e; for a in keyuser:/home/keyuser root:/root; do \
               u=${a%%:*}; h=${a#*:}; mkdir -p \"$h/.ssh\"; \
               printf '%s\\n' \"$1\" > \"$h/.ssh/authorized_keys\"; \
               chmod 700 \"$h/.ssh\"; chmod 600 \"$h/.ssh/authorized_keys\"; \
               chown -R \"$u:$u\" \"$h/.ssh\"; done",
            &[public.trim()],
        );
        wait_for_banner(sshd.port, Duration::from_secs(30));
        Some(sshd)
    }

    fn root_sh(&self, script: &str, args: &[&str]) -> String {
        let mut all = vec!["exec", &self.id, "sh", "-c", script, "sh"];
        all.extend_from_slice(args);
        docker_ok(&all)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn user(&self, a: Account) -> &'static str {
        a.name()
    }

    pub fn target(&self, a: Account) -> String {
        format!("{}@127.0.0.1:{}", a.name(), self.port)
    }

    pub fn client_key(&self) -> &Path {
        &self.client_key
    }

    /// Written as private files: ssh refuses a key others can read.
    pub fn put_hub_key(&self, data_dir: &Path) {
        let platform = hub_platform::native();
        let dir = data_dir.join("ssh");
        platform.create_private_dir(&dir).expect("<data>/ssh");
        let private = std::fs::read(&self.client_key).expect("the client key");
        let public = std::fs::read(self.client_key.with_extension("pub")).expect(".pub");
        platform
            .write_private_file(&dir.join("id_ed25519"), &private)
            .expect("write id_ed25519");
        std::fs::write(dir.join("id_ed25519.pub"), public).expect("write id_ed25519.pub");
    }

    pub fn host_fingerprint(&self) -> String {
        let line = self.root_sh("ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub", &[]);
        line.split_whitespace()
            .nth(1)
            .unwrap_or_else(|| panic!("no fingerprint in {line:?}"))
            .to_string()
    }

    pub fn exec(&self, a: Account, sh: &str) -> Output {
        let home = format!("HOME={}", a.home());
        docker(&[
            "exec",
            "-u",
            a.name(),
            "-e",
            &home,
            &self.id,
            "sh",
            "-c",
            sh,
        ])
    }

    pub fn sshd_log(&self) -> String {
        let out = docker(&["logs", &self.id]);
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    pub fn replace_host_key(&self) {
        let restarts = |log: &str| log.matches("Received SIGHUP").count();
        let before = restarts(&self.sshd_log());
        self.root_sh(
            "rm -f /etc/ssh/ssh_host_*_key /etc/ssh/ssh_host_*_key.pub && ssh-keygen -A \
             && kill -HUP 1",
            &[],
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while restarts(&self.sshd_log()) <= before {
            assert!(Instant::now() < deadline, "sshd did not restart");
            std::thread::sleep(Duration::from_millis(100));
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while !listening_last(&self.sshd_log()) {
            assert!(Instant::now() < deadline, "sshd did not listen again");
            std::thread::sleep(Duration::from_millis(100));
        }
        wait_for_banner(self.port, Duration::from_secs(30));
    }

    pub fn remove_authorized_keys(&self, a: Account) {
        let file = format!("{}/.ssh/authorized_keys", a.home());
        self.root_sh("rm -f \"$1\"", &[&file]);
    }

    pub fn set_password(&self, a: Account, password: &str) {
        self.root_sh(
            "printf '%s:%s\\n' \"$1\" \"$2\" | chpasswd",
            &[a.name(), password],
        );
    }

    pub fn set_session_env(&self, vars: &[(&str, &str)]) {
        for (name, value) in vars {
            assert!(!value.contains('"'), "{name}: no \" in values");
            let line = format!("{name}=\"{value}\"");
            self.root_sh("printf '%s\\n' \"$1\" >> /etc/environment", &[&line]);
        }
    }

    /// Not `docker network disconnect`: on Docker Desktop the port on this machine sometimes did
    /// not come back.
    pub fn disconnect_network(&self) {
        self.root_sh(
            "set -e; ip route show default > /run/hub-test-route; \
             dev=$(sed -n 's/.* dev \\([^ ]*\\).*/\\1/p' /run/hub-test-route); \
             ip link set \"$dev\" down",
            &[],
        );
    }

    pub fn reconnect_network(&self) {
        self.root_sh(
            "set -e; dev=$(sed -n 's/.* dev \\([^ ]*\\).*/\\1/p' /run/hub-test-route); \
             ip link set \"$dev\" up; ip route replace $(cat /run/hub-test-route)",
            &[],
        );
        wait_for_banner(self.port, Duration::from_secs(30));
    }

    pub fn linux_exe() -> Option<PathBuf> {
        match std::env::var_os(EXE_ENV).filter(|v| !v.is_empty()) {
            Some(path) => Some(PathBuf::from(path)),
            None if hub_platform::host_os() == hub_platform::HostOs::Linux => Some(hub_exe()),
            None => None,
        }
    }

    pub fn install_hub(&self, a: Account) -> serde_json::Value {
        let exe = Sshd::linux_exe().expect("no Linux alweice-hub (HUB_TEST_SSHD_EXE)");
        let n = INSTALLS.fetch_add(1, Ordering::SeqCst);
        let copy = format!("/tmp/alweice-hub-{n}");
        let to = format!("{}:{copy}", self.id);
        docker_ok(&["cp", &exe.to_string_lossy(), &to]);
        self.root_sh(
            "chown \"$1\" \"$2\" && chmod 755 \"$2\"",
            &[a.name(), &copy],
        );
        let out = self.exec(a, &format!("cd ~ && {copy} install"));
        assert!(
            out.status.success(),
            "install in the container failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        self.hub_status(a)
    }

    pub fn hub_status(&self, a: Account) -> serde_json::Value {
        let out = self.exec(a, "~/.alweice-hub/bin/alweice-hub status --json");
        let stdout = String::from_utf8_lossy(&out.stdout);
        serde_json::from_str(stdout.trim()).unwrap_or_else(|e| {
            panic!(
                "status --json: {e}: {stdout}{}",
                String::from_utf8_lossy(&out.stderr)
            )
        })
    }

    pub fn host_gateway() -> &'static str {
        "host.docker.internal"
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

fn listening_last(log: &str) -> bool {
    log.trim_end()
        .lines()
        .last()
        .is_some_and(|line| line.starts_with("Server listening on"))
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.id])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}
