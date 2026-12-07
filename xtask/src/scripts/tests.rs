//! `render-scripts`, and the functions of the rendered scripts: PowerShell on Windows, POSIX sh
//! (dash where there is one) on Linux. Nothing here runs as far as the executable's `install`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use hub_client::testing::fake_release::FakeRelease;

use super::*;

const VERSION: &str = "0.3.1";
const BASE: &str = "https://example.test/releases/download";
const HASH_A: &str = "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb"; // "a"

fn template(script: Script) -> String {
    fs::read_to_string(script.template()).unwrap()
}

/// Both scripts rendered into a new folder.
fn rendered(base: &str, with_main: bool) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    render_to(VERSION, base, dir.path(), with_main).unwrap();
    let ps1 = dir.path().join("install.ps1");
    let sh = dir.path().join("install.sh");
    (dir, ps1, sh)
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn entries(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

// ---- render ----

#[test]
fn render_fills_every_placeholder() {
    for script in SCRIPTS {
        let out = render(&template(script), script, VERSION, BASE, true).unwrap();
        for placeholder in PLACEHOLDERS {
            assert!(
                !out.contains(placeholder),
                "{}: {placeholder}",
                script.name()
            );
        }
        assert!(out.contains(&format!("'{VERSION}'")), "{}", script.name());
        assert!(out.contains(&format!("'{BASE}'")), "{}", script.name());
        assert_eq!(out.lines().last(), Some(script.main_call()));
        assert!(!out.contains('\r'), "{}: LF only", script.name());
    }
}

#[test]
fn render_without_main_ends_with_an_empty_line() {
    for script in SCRIPTS {
        let out = render(&template(script), script, VERSION, BASE, false).unwrap();
        assert_eq!(out.lines().last(), Some(""), "{}", script.name());
        assert!(
            !out.lines().any(|l| l == script.main_call()),
            "{}",
            script.name()
        );
    }
}

#[test]
fn render_rejects_missing_and_unknown_placeholders() {
    let cases = [
        ("@BASE@\n@MAIN@\n", "no @VERSION@"),
        ("@VERSION@\n@MAIN@\n", "no @BASE@"),
        ("@VERSION@ @BASE@\n", "no @MAIN@"),
        ("@MAIN@\n@VERSION@ @BASE@\n", "not the last line"),
        ("@VERSION@ @BASE@ @MAIN@\n", "not a line of its own"),
        ("@VERSION@ @BASE@\n@MAIN@\n@MAIN@\n", "more than once"),
        (
            "@VERSION@ @BASE@ @OTHER@\n@MAIN@\n",
            "unknown placeholder @OTHER@",
        ),
    ];
    for (template, expected) in cases {
        let err = render(template, Script::Sh, VERSION, BASE, true).unwrap_err();
        assert!(err.contains(expected), "{template:?}: {err}");
    }
    let ok = render(
        "x @VERSION@ @BASE@ $@ @(1) a@b.c\n@MAIN@\n",
        Script::Sh,
        VERSION,
        BASE,
        true,
    );
    assert!(ok.is_ok(), "{ok:?}");
}

#[test]
fn render_checks_the_version_and_base() {
    let t = template(Script::Sh);
    assert!(render(&t, Script::Sh, "v0.3.1", BASE, true).is_err());
    assert!(render(&t, Script::Sh, "0.3", BASE, true).is_err());
    assert!(render(&t, Script::Sh, VERSION, "ftp://x", true).is_err());
    assert!(render(&t, Script::Sh, VERSION, "https://x/'; rm -rf ~", true).is_err());
    let out = render(&t, Script::Sh, VERSION, "https://x/r/", true).unwrap();
    assert!(out.contains("'https://x/r'"));
}

#[test]
fn rendered_scripts_have_no_test_switch() {
    let (_dir, ps1, sh) = rendered(BASE, true);
    for path in [ps1, sh] {
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("TEST"), "{}", path.display());
        assert!(!text.contains("HUB_TEST_"), "{}", path.display());
    }
}

/// `exit` would close the user's own PowerShell window under `irm | iex`.
fn has_exit_word(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.match_indices("exit").any(|(i, _)| {
        let before = lower[..i].chars().next_back();
        let after = lower[i + 4..].chars().next();
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        !word(before) && !word(after)
    })
}

#[test]
fn exit_word_check() {
    assert!(has_exit_word("if ($x) { exit 1 }"));
    assert!(has_exit_word("EXIT"));
    assert!(!has_exit_word("$LASTEXITCODE -ne 0"));
    assert!(!has_exit_word("exited"));
}

#[test]
fn ps1_never_exits_and_sets_up_downloads_first() {
    let (_dir, ps1, _sh) = rendered(BASE, true);
    let text = fs::read_to_string(ps1).unwrap();
    assert!(!has_exit_word(&text), "install.ps1 must throw, never exit");
    let code: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .collect();
    assert_eq!(code[0], "$ProgressPreference = 'SilentlyContinue'");
    assert!(
        code[1].contains("[Net.SecurityProtocolType]::Tls12"),
        "{}",
        code[1]
    );
    assert!(text.contains("Invoke-WebRequest -UseBasicParsing"));
}

#[test]
fn sh_is_posix_with_set_eu() {
    let (_dir, _ps1, sh) = rendered(BASE, true);
    let text = fs::read_to_string(sh).unwrap();
    assert!(text.starts_with("#!/bin/sh\n"));
    assert!(text.lines().any(|l| l == "set -eu"));
    for bashism in [
        "[[",
        "function ",
        "local ",
        "source ",
        "$'",
        "<<<",
        "pipefail",
    ] {
        assert!(!text.contains(bashism), "{bashism}");
    }
}

// ---- PowerShell (Windows) ----

#[cfg(windows)]
mod powershell {
    use super::*;

    /// Runs `body` in Windows PowerShell after dot-sourcing `script`.
    fn ps(script: &Path, body: &str, env: &[(&str, &str)]) -> Output {
        let quoted = script.display().to_string().replace('\'', "''");
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &format!(". '{quoted}'; {body}"),
        ]);
        for name in [
            "ALWEICE_HUB_PORT",
            "ALWEICE_HUB_WITH_WEB",
            "PROCESSOR_ARCHITEW6432",
        ] {
            cmd.env_remove(name);
        }
        for (name, value) in env {
            cmd.env(name, value);
        }
        cmd.output().unwrap()
    }

    /// Runs `call` and prints `THROWN: <message>` or `NO-THROW`.
    fn catching(call: &str) -> String {
        format!("try {{ {call}; 'NO-THROW' }} catch {{ 'THROWN: ' + $_.Exception.Message }}")
    }

    #[test]
    fn windows_build_before_24h2_is_refused() {
        let (_dir, ps1, _sh) = rendered(BASE, false);
        let out = text(&ps(
            &ps1,
            &catching("Test-AlweiceHubWindowsBuild -Build 22631"),
            &[],
        ));
        assert!(out.contains("THROWN: "), "{out}");
        assert!(out.contains("build 22631"), "{out}");
        assert!(
            out.contains("Supported platforms: Windows 11 24H2+ x64, Linux x86_64, Linux aarch64."),
            "{out}"
        );
        let out = text(&ps(
            &ps1,
            &catching("Test-AlweiceHubWindowsBuild -Build 26100"),
            &[],
        ));
        assert!(out.contains("NO-THROW"), "{out}");
    }

    #[test]
    fn arm64_is_refused() {
        let (_dir, ps1, _sh) = rendered(BASE, false);
        let out = text(&ps(
            &ps1,
            &catching("Test-AlweiceHubPlatform"),
            &[("PROCESSOR_ARCHITECTURE", "ARM64")],
        ));
        assert!(
            out.contains(
                "THROWN: Supported platforms: Windows 11 24H2+ x64, Linux x86_64, Linux aarch64."
            ),
            "{out}"
        );
    }

    #[test]
    fn asset_downloads_and_a_404_throws() {
        let server = FakeRelease::start();
        server.put(VERSION, "a.bin", b"a");
        let (dir, ps1, _sh) = rendered(BASE, false);
        let to = dir.path().join("a.bin");
        let call = format!(
            "Get-AlweiceHubAsset -Base '{}' -Version '{VERSION}' -Name 'a.bin' -OutFile '{}'",
            server.base(),
            to.display()
        );
        let out = text(&ps(&ps1, &catching(&call), &[]));
        assert!(out.contains("NO-THROW"), "{out}");
        assert_eq!(fs::read(&to).unwrap(), b"a");

        let missing = dir.path().join("SHA256SUMS");
        let call = format!(
            "Get-AlweiceHubAsset -Base '{}' -Version '{VERSION}' -Name 'SHA256SUMS' -OutFile '{}'",
            server.base(),
            missing.display()
        );
        let out = text(&ps(&ps1, &catching(&call), &[]));
        assert!(out.contains("THROWN: Download failed: SHA256SUMS"), "{out}");
        assert!(!missing.exists());
    }

    #[test]
    fn checksum_matches_or_throws() {
        let (dir, ps1, _sh) = rendered(BASE, false);
        let sums = dir.path().join("SHA256SUMS");
        fs::write(&sums, format!("{HASH_A}  a.bin\n")).unwrap();
        let file = dir.path().join("a.bin");
        let call = |name: &str| {
            catching(&format!(
                "Test-AlweiceHubChecksum -SumsFile '{}' -File '{}' -Name '{name}'",
                sums.display(),
                file.display()
            ))
        };
        fs::write(&file, b"a").unwrap();
        let out = text(&ps(&ps1, &call("a.bin"), &[]));
        assert!(out.contains("NO-THROW"), "{out}");
        let out = text(&ps(&ps1, &call("other.bin"), &[]));
        assert!(
            out.contains("THROWN: Checksum mismatch: other.bin"),
            "{out}"
        );
        fs::write(&file, b"b").unwrap();
        let out = text(&ps(&ps1, &call("a.bin"), &[]));
        assert!(out.contains("THROWN: Checksum mismatch: a.bin"), "{out}");
        assert!(!file.exists(), "a file that does not match is deleted");
    }

    /// The whole script the way `irm | iex` runs it, against a Release that answers 404: it
    /// fails at the first download, says so, and leaves its temporary folder behind nowhere.
    #[test]
    fn failed_download_fails_the_script_and_cleans_up() {
        let server = FakeRelease::start();
        let (dir, ps1, _sh) = rendered(&server.base(), true);
        let temp = dir.path().join("temp");
        fs::create_dir(&temp).unwrap();
        let output = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("iex (Get-Content '{}' -Raw)", ps1.display()),
            ])
            .env("TEMP", &temp)
            .env("TMP", &temp)
            .env_remove("PROCESSOR_ARCHITEW6432")
            .output()
            .unwrap();
        let out = text(&output);
        assert!(!output.status.success(), "{out}");
        assert!(out.contains("Download failed: SHA256SUMS"), "{out}");
        assert_eq!(server.requests(), [format!("/v{VERSION}/SHA256SUMS")]);
        assert_eq!(
            entries(&temp),
            Vec::<String>::new(),
            "the temporary folder is removed"
        );
    }
}

// ---- sh (Linux) ----

#[cfg(unix)]
mod sh {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// dash where there is one (it refuses bash syntax), else the system's sh.
    fn shell() -> &'static str {
        if Path::new("/bin/dash").exists() {
            "/bin/dash"
        } else {
            "/bin/sh"
        }
    }

    /// Runs `body` after `. <script>` and `set +e`, with `path` as PATH.
    fn sh(script: &Path, body: &str, path: &str) -> Output {
        Command::new(shell())
            .args([
                "-c",
                &format!(". \"$0\"; set +e; {body}"),
                &script.display().to_string(),
            ])
            .env("PATH", path)
            .output()
            .unwrap()
    }

    fn system_path() -> String {
        std::env::var("PATH").unwrap()
    }

    /// A folder of fake tools: each `(name, body)` becomes an executable sh script.
    fn fake_bin(tools: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in tools {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    fn uname(os: &str, arch: &str) -> String {
        format!("case \"$1\" in -s) echo {os} ;; -m) echo {arch} ;; esac")
    }

    const PLATFORMS: &str =
        "Supported platforms: Windows 11 24H2+ x64, Linux x86_64, Linux aarch64.";

    #[test]
    fn check_platform_refuses_other_systems_and_root() {
        let (_dir, _ps1, script) = rendered(BASE, false);
        for (os, arch, expected) in [
            ("Darwin", "x86_64", PLATFORMS),
            ("Linux", "armv7l", PLATFORMS),
            ("Linux", "i686", PLATFORMS),
        ] {
            let bin = fake_bin(&[("uname", &uname(os, arch))]);
            let path = format!("{}:{}", bin.path().display(), system_path());
            let out = text(&sh(&script, "check_platform; echo \"code=$?\"", &path));
            assert!(out.contains(expected), "{os} {arch}: {out}");
            assert!(out.contains("code=1"), "{os} {arch}: {out}");
        }
        let bin = fake_bin(&[("uname", &uname("Linux", "x86_64")), ("id", "echo 0")]);
        let path = format!("{}:{}", bin.path().display(), system_path());
        let out = text(&sh(&script, "check_platform; echo \"code=$?\"", &path));
        assert!(
            out.contains("Run this as a normal user, not root."),
            "{out}"
        );
        assert!(out.contains("code=1"), "{out}");
        let bin = fake_bin(&[("uname", &uname("Linux", "aarch64")), ("id", "echo 1000")]);
        let path = format!("{}:{}", bin.path().display(), system_path());
        let out = text(&sh(
            &script,
            "check_platform; echo \"code=$? $ALWEICE_HUB_ASSET\"",
            &path,
        ));
        assert!(
            out.contains("code=0 alweice-hub-aarch64-unknown-linux-musl"),
            "{out}"
        );
    }

    #[test]
    fn check_tools_names_what_is_missing() {
        let (_dir, _ps1, script) = rendered(BASE, false);
        let empty = fake_bin(&[]);
        let out = text(&sh(
            &script,
            "check_tools; echo \"code=$?\"",
            &empty.path().display().to_string(),
        ));
        assert!(
            out.contains("Missing a download tool: install curl or wget."),
            "{out}"
        );
        assert!(out.contains("code=1"), "{out}");
        let only_curl = fake_bin(&[("curl", "exit 0")]);
        let out = text(&sh(
            &script,
            "check_tools; echo \"code=$?\"",
            &only_curl.path().display().to_string(),
        ));
        assert!(
            out.contains("Missing a checksum tool: install sha256sum (coreutils) or shasum."),
            "{out}"
        );
        assert!(out.contains("code=1"), "{out}");
        let both = fake_bin(&[("wget", "exit 0"), ("shasum", "exit 0")]);
        let out = text(&sh(
            &script,
            "check_tools; echo \"code=$? $ALWEICE_HUB_FETCH $ALWEICE_HUB_SUM\"",
            &both.path().display().to_string(),
        ));
        assert!(out.contains("code=0 wget shasum"), "{out}");
    }

    #[test]
    fn download_fetches_and_a_404_fails() {
        let server = FakeRelease::start();
        server.put(VERSION, "a.bin", b"a");
        let (dir, _ps1, script) = rendered(BASE, false);
        let to = dir.path().join("a.bin");
        let body = format!(
            "download '{}/v{VERSION}/a.bin' '{}'; echo \"code=$?\"",
            server.base(),
            to.display()
        );
        let out = text(&sh(&script, &body, &system_path()));
        assert!(out.contains("code=0"), "{out}");
        assert_eq!(fs::read(&to).unwrap(), b"a");
        let missing = dir.path().join("SHA256SUMS");
        let body = format!(
            "download '{}/v{VERSION}/SHA256SUMS' '{}'; echo \"code=$?\"",
            server.base(),
            missing.display()
        );
        let out = text(&sh(&script, &body, &system_path()));
        assert!(out.contains("Download failed: SHA256SUMS"), "{out}");
        assert!(out.contains("code=1"), "{out}");
        assert!(!missing.exists());
    }

    #[test]
    fn verify_matches_or_fails() {
        let (dir, _ps1, script) = rendered(BASE, false);
        let sums = dir.path().join("SHA256SUMS");
        fs::write(&sums, format!("{HASH_A}  a.bin\n")).unwrap();
        let file = dir.path().join("a.bin");
        let body = |name: &str| {
            format!(
                "verify '{}' '{}' '{name}'; echo \"code=$?\"",
                sums.display(),
                file.display()
            )
        };
        fs::write(&file, b"a").unwrap();
        let out = text(&sh(&script, &body("a.bin"), &system_path()));
        assert!(out.contains("code=0"), "{out}");
        let out = text(&sh(&script, &body("other.bin"), &system_path()));
        assert!(out.contains("Checksum mismatch: other.bin"), "{out}");
        fs::write(&file, b"b").unwrap();
        let out = text(&sh(&script, &body("a.bin"), &system_path()));
        assert!(out.contains("Checksum mismatch: a.bin"), "{out}");
        assert!(out.contains("code=1"), "{out}");
        assert!(!file.exists(), "a file that does not match is deleted");
    }

    /// The whole script the way `curl | sh` runs it, against a Release that answers 404.
    #[test]
    fn failed_download_fails_the_script_and_cleans_up() {
        let server = FakeRelease::start();
        let (dir, _ps1, script) = rendered(&server.base(), true);
        let temp = dir.path().join("temp");
        fs::create_dir(&temp).unwrap();
        let bin = fake_bin(&[("id", "echo 1000")]);
        let output = Command::new(shell())
            .stdin(fs::File::open(&script).unwrap())
            .env("TMPDIR", &temp)
            .env(
                "PATH",
                format!("{}:{}", bin.path().display(), system_path()),
            )
            .output()
            .unwrap();
        let out = text(&output);
        assert!(!output.status.success(), "{out}");
        assert!(out.contains("Download failed: SHA256SUMS"), "{out}");
        assert_eq!(server.requests(), [format!("/v{VERSION}/SHA256SUMS")]);
        assert_eq!(
            entries(&temp),
            Vec::<String>::new(),
            "the temporary folder is removed"
        );
    }
}

// ---- README ----

/// Where GitHub Pages serves the scripts (`release.yml`'s pages job publishes them there).
const PAGES_URL: &str = "https://always0537.github.io/alweice-hub";

/// The README's install commands are the Pages addresses the scripts are published to, and the
/// Release location it names is the base `render-scripts` gets in `release.yml`.
#[test]
fn readme_matches_what_is_published() {
    let readme = fs::read_to_string(repo_root().join("README.md")).unwrap();
    let commands = [
        format!("irm {PAGES_URL}/install.ps1 | iex"),
        format!("curl -fsSL {PAGES_URL}/install.sh | sh"),
    ];
    for command in &commands {
        assert!(readme.contains(command.as_str()), "README: {command}");
    }
    assert!(
        readme.contains(&format!(
            "{}/v<version>/",
            hub_client::release::PRODUCTION_RELEASE_BASE
        )),
        "README does not name the Release location"
    );
    // The templates' own usage lines say the same.
    assert!(template(Script::Ps1).contains(commands[0].as_str()));
    assert!(template(Script::Sh).contains(commands[1].as_str()));
    let workflow = fs::read_to_string(
        repo_root()
            .join(".github")
            .join("workflows")
            .join("release.yml"),
    )
    .unwrap();
    assert!(workflow.contains(&format!(
        "--base {}",
        hub_client::release::PRODUCTION_RELEASE_BASE
    )));
}
