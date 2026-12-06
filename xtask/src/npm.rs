//! `npm-assemble` (the npm package from the native executables) and `npm-decision` (publish,
//! skip or fail when re-running a release).

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ci::npm_program;
use crate::{USAGE, repo_root, versions};

pub const PACKAGE_NAME: &str = "@alweice0537/alweice-hub";

/// `native/<key>/<file>` of every executable the package carries.
pub const NATIVE_FILES: &[&str] = &[
    "native/win32-x64/alweice-hub.exe",
    "native/win32-x64/alweice-hubw.exe",
    "native/linux-x64/alweice-hub",
    "native/linux-arm64/alweice-hub",
];

const NATIVE_KEYS: &[&str] = &["win32-x64", "linux-x64", "linux-arm64"];

/// Files npm includes besides `native/`.
const FIXED_FILES: &[&str] = &["package.json", "bin/alweice-hub.js", "README.md", "LICENSE"];

pub fn is_commit_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Appends `name=value` lines to `$GITHUB_OUTPUT` when it is set.
fn github_output(lines: &[(&str, &str)]) -> Result<(), String> {
    let Some(path) = std::env::var_os("GITHUB_OUTPUT").filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("Cannot open GITHUB_OUTPUT: {e}"))?;
    for (name, value) in lines {
        writeln!(f, "{name}={value}").map_err(|e| format!("Cannot write GITHUB_OUTPUT: {e}"))?;
    }
    Ok(())
}

/// Reads `--name value` pairs and bare `--flag`s; anything else is an error.
fn parse_flags(
    args: &[String],
    valued: &[&str],
    bare: &[&str],
) -> Result<std::collections::HashMap<String, String>, String> {
    let mut found = std::collections::HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if bare.contains(&a) {
            found.insert(a.to_string(), String::new());
        } else if valued.contains(&a) {
            i += 1;
            let v = args.get(i).ok_or_else(|| format!("{a} needs a value"))?;
            found.insert(a.to_string(), v.clone());
        } else {
            return Err(format!("Unexpected argument {a}"));
        }
        i += 1;
    }
    Ok(found)
}

pub struct AssembleOptions {
    /// Holds `package.json`, `bin/alweice-hub.js`, `README.md` and `LICENSE`.
    pub npm_dir: PathBuf,
    pub workspace_version: String,
    /// Holds `<key>/<executable>`.
    pub native: PathBuf,
    pub commit: String,
    pub out: PathBuf,
    pub allow_missing: bool,
    pub package_version: Option<String>,
}

#[derive(Debug)]
pub struct Assembled {
    pub tgz: PathBuf,
    pub version: String,
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("Cannot copy {} to {}: {e}", from.display(), to.display()))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("Cannot chmod {}: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// The `files[].path` list and the tarball name from `npm pack --json`.
fn parse_pack_json(stdout: &str) -> Result<(String, BTreeSet<String>), String> {
    let value: serde_json::Value = serde_json::from_str(stdout)
        .map_err(|e| format!("Cannot parse npm pack --json: {e}\n{stdout}"))?;
    let entry = value
        .as_array()
        .and_then(|a| a.first())
        .ok_or_else(|| format!("npm pack --json printed no package:\n{stdout}"))?;
    let filename = entry["filename"]
        .as_str()
        .ok_or("npm pack --json has no filename")?
        .to_string();
    let files = entry["files"]
        .as_array()
        .ok_or("npm pack --json has no files")?
        .iter()
        .filter_map(|f| f["path"].as_str().map(|p| p.replace('\\', "/")))
        .collect();
    Ok((filename, files))
}

/// What differs between the packed files and the expected ones; empty when they match.
pub fn file_list_difference(got: &BTreeSet<String>, want: &BTreeSet<String>) -> Vec<String> {
    let mut diff: Vec<String> = got
        .difference(want)
        .map(|f| format!("unexpected: {f}"))
        .collect();
    diff.extend(want.difference(got).map(|f| format!("missing: {f}")));
    diff
}

pub fn assemble(o: &AssembleOptions) -> Result<Assembled, String> {
    if !is_commit_sha(&o.commit) {
        return Err(format!(
            "--commit {} is not a 40-digit hexadecimal git sha",
            o.commit
        ));
    }
    // npm pack runs inside <out>/package and would resolve a relative destination from there.
    let out_dir = std::path::absolute(&o.out)
        .map_err(|e| format!("Cannot resolve {}: {e}", o.out.display()))?;
    let template_path = o.npm_dir.join("package.json");
    let template = std::fs::read_to_string(&template_path)
        .map_err(|e| format!("Cannot read {}: {e}", template_path.display()))?;
    let mut manifest: serde_json::Value = serde_json::from_str(&template)
        .map_err(|e| format!("Cannot parse {}: {e}", template_path.display()))?;
    let template_version = manifest["version"]
        .as_str()
        .ok_or("npm/package.json has no version")?
        .to_string();
    if template_version != o.workspace_version {
        return Err(format!(
            "npm/package.json has version {template_version}, the workspace has {}",
            o.workspace_version
        ));
    }
    let version = o.package_version.clone().unwrap_or(template_version);
    let object = manifest
        .as_object_mut()
        .ok_or("npm/package.json is not a JSON object")?;
    object.insert("version".to_string(), version.clone().into());
    object.insert("buildCommit".to_string(), o.commit.clone().into());

    let mut missing = Vec::new();
    let mut present = Vec::new();
    for rel in NATIVE_FILES {
        let source = o.native.join(rel.trim_start_matches("native/"));
        if source.is_file() {
            present.push(*rel);
        } else {
            missing.push(rel.to_string());
        }
    }
    if !missing.is_empty() {
        if !o.allow_missing {
            return Err(format!(
                "Missing in {}:\n  {}",
                o.native.display(),
                missing.join("\n  ")
            ));
        }
        for m in &missing {
            eprintln!("warning: {m} is missing; the package will not have it");
        }
    }

    let package = out_dir.join("package");
    if package.exists() {
        std::fs::remove_dir_all(&package)
            .map_err(|e| format!("Cannot remove {}: {e}", package.display()))?;
    }
    std::fs::create_dir_all(&package)
        .map_err(|e| format!("Cannot create {}: {e}", package.display()))?;
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())? + "\n";
    std::fs::write(package.join("package.json"), text)
        .map_err(|e| format!("Cannot write package.json: {e}"))?;
    for rel in ["bin/alweice-hub.js", "README.md", "LICENSE"] {
        copy(&o.npm_dir.join(rel), &package.join(rel))?;
    }
    // Whole folders, so anything else in them shows up in the file list check below.
    for key in NATIVE_KEYS {
        let dir = o.native.join(key);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let entry = entry.map_err(|e| format!("Cannot read {}: {e}", dir.display()))?;
            if !entry.path().is_file() {
                return Err(format!(
                    "unexpected: native/{key}/{} is not a file",
                    entry.file_name().to_string_lossy()
                ));
            }
            let target = package.join("native").join(key).join(entry.file_name());
            copy(&entry.path(), &target)?;
            if key.starts_with("linux-") {
                make_executable(&target)?;
            }
        }
    }

    let out = Command::new(npm_program("npm"))
        .args(["pack", "--json", "--pack-destination"])
        .arg(&out_dir)
        .current_dir(&package)
        .output()
        .map_err(|e| format!("Cannot run npm pack: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(format!(
            "npm pack failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let (filename, files) = parse_pack_json(&stdout)?;
    let want: BTreeSet<String> = FIXED_FILES
        .iter()
        .chain(present.iter())
        .map(|s| s.to_string())
        .collect();
    let diff = file_list_difference(&files, &want);
    if !diff.is_empty() {
        return Err(format!(
            "The package does not hold exactly the expected files:\n  {}",
            diff.join("\n  ")
        ));
    }
    let tgz = out_dir.join(filename);
    Ok(Assembled { tgz, version })
}

pub fn assemble_main(args: &[String]) -> bool {
    let run = || -> Result<Assembled, String> {
        let flags = parse_flags(
            args,
            &["--native", "--commit", "--out", "--package-version"],
            &["--allow-missing"],
        )?;
        let need = |name: &str| {
            flags
                .get(name)
                .cloned()
                .ok_or_else(|| format!("{name} is required"))
        };
        let root = repo_root();
        let opts = AssembleOptions {
            npm_dir: root.join("npm"),
            workspace_version: versions::workspace_version(&root)?,
            native: PathBuf::from(need("--native")?),
            commit: need("--commit")?,
            out: PathBuf::from(need("--out")?),
            allow_missing: flags.contains_key("--allow-missing"),
            package_version: flags.get("--package-version").cloned(),
        };
        let assembled = assemble(&opts)?;
        let tgz = assembled.tgz.to_string_lossy().into_owned();
        github_output(&[("tgz", &tgz), ("version", &assembled.version)])?;
        Ok(assembled)
    };
    match run() {
        Ok(a) => {
            println!("{}", a.tgz.display());
            true
        }
        Err(e) => {
            eprintln!("{e}");
            if e.contains("is required") || e.starts_with("Unexpected argument") {
                eprint!("{USAGE}");
            }
            false
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Publish,
    Skip,
}

impl Decision {
    fn as_str(self) -> &'static str {
        match self {
            Decision::Publish => "publish",
            Decision::Skip => "skip",
        }
    }
}

/// Decides from `npm view <package>@<version> buildCommit`: not on npm → publish; on npm from
/// this commit → skip; anything else fails with the reason.
pub fn npm_decision(
    version: &str,
    status: Option<i32>,
    stdout: &str,
    stderr: &str,
    commit: &str,
) -> Result<Decision, String> {
    let raw = || {
        format!(
            "npm view failed or printed something unexpected.\nstdout:\n{stdout}\nstderr:\n{stderr}"
        )
    };
    if status != Some(0) {
        return if stderr.contains("E404") {
            Ok(Decision::Publish)
        } else {
            Err(raw())
        };
    }
    let found = stdout.trim();
    if found.is_empty() {
        return Err(format!(
            "{version} is already on npm from commit (unknown), this build is {commit}"
        ));
    }
    if !is_commit_sha(found) {
        return Err(raw());
    }
    if found.eq_ignore_ascii_case(commit) {
        Ok(Decision::Skip)
    } else {
        Err(format!(
            "{version} is already on npm from commit {found}, this build is {commit}"
        ))
    }
}

pub fn decision_main(args: &[String]) -> bool {
    let run = || -> Result<Decision, String> {
        let flags = parse_flags(args, &["--version", "--commit"], &[])?;
        let version = flags.get("--version").ok_or("--version is required")?;
        let commit = flags.get("--commit").ok_or("--commit is required")?;
        if !is_commit_sha(commit) {
            return Err(format!(
                "--commit {commit} is not a 40-digit hexadecimal git sha"
            ));
        }
        let out = Command::new(npm_program("npm"))
            .args(["view", &format!("{PACKAGE_NAME}@{version}"), "buildCommit"])
            .output()
            .map_err(|e| format!("Cannot run npm view: {e}"))?;
        let decision = npm_decision(
            version,
            out.status.code(),
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
            commit,
        )?;
        github_output(&[("decision", decision.as_str())])?;
        Ok(decision)
    };
    match run() {
        Ok(d) => {
            println!("{}", d.as_str());
            true
        }
        Err(e) => {
            eprintln!("{e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
    const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba98";

    fn decide(status: Option<i32>, stdout: &str, stderr: &str) -> Result<Decision, String> {
        npm_decision("0.2.0", status, stdout, stderr, SHA)
    }

    #[test]
    fn not_on_npm_publishes() {
        let stderr = "npm error code E404\nnpm error 404 No match found for version 0.2.0\n";
        assert_eq!(decide(Some(1), "", stderr), Ok(Decision::Publish));
    }

    #[test]
    fn same_commit_skips() {
        assert_eq!(decide(Some(0), &format!("{SHA}\n"), ""), Ok(Decision::Skip));
    }

    #[test]
    fn other_commit_fails_with_both_shas() {
        assert_eq!(
            decide(Some(0), &format!("{OTHER}\n"), ""),
            Err(format!(
                "0.2.0 is already on npm from commit {OTHER}, this build is {SHA}"
            ))
        );
    }

    #[test]
    fn no_build_commit_fails_as_unknown() {
        assert_eq!(
            decide(Some(0), "\n", ""),
            Err(format!(
                "0.2.0 is already on npm from commit (unknown), this build is {SHA}"
            ))
        );
    }

    #[test]
    fn other_failures_carry_npm_output() {
        for (status, stdout, stderr) in [
            (Some(1), "", "npm error code ENOTFOUND\nnpm error network"),
            (None, "", "killed"),
            (Some(0), "something else\n", ""),
            (Some(0), &format!("{SHA}\n{OTHER}\n") as &str, ""),
            (Some(0), "0123456789abcdef", ""),
        ] {
            let err = decide(status, stdout, stderr).unwrap_err();
            assert!(err.contains(stdout.trim()), "{err}");
            assert!(err.contains(stderr), "{err}");
            assert!(err.starts_with("npm view failed"), "{err}");
        }
    }

    #[test]
    fn shas() {
        assert!(is_commit_sha(SHA));
        assert!(!is_commit_sha(&SHA[..39]));
        assert!(!is_commit_sha(&format!("{}g", &SHA[..39])));
    }

    #[test]
    fn file_list_differences() {
        let set = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        assert!(file_list_difference(&set(&["a", "b"]), &set(&["a", "b"])).is_empty());
        assert_eq!(
            file_list_difference(&set(&["a", "c"]), &set(&["a", "b"])),
            ["unexpected: c", "missing: b"]
        );
    }

    /// A `native` folder with an empty file for each executable, and an `npm` folder copied
    /// from the repo.
    fn fixture() -> (tempfile::TempDir, AssembleOptions) {
        let dir = tempfile::tempdir().unwrap();
        let native = dir.path().join("native");
        for rel in NATIVE_FILES {
            let path = native.join(rel.trim_start_matches("native/"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"").unwrap();
        }
        let npm_dir = dir.path().join("npm");
        for rel in ["package.json", "bin/alweice-hub.js", "README.md", "LICENSE"] {
            copy(&repo_root().join("npm").join(rel), &npm_dir.join(rel)).unwrap();
        }
        let opts = AssembleOptions {
            npm_dir,
            workspace_version: versions::workspace_version(&repo_root()).unwrap(),
            native,
            commit: SHA.to_string(),
            out: dir.path().join("out"),
            allow_missing: false,
            package_version: None,
        };
        (dir, opts)
    }

    /// The file list and `package.json` inside a tarball, read with `tar`.
    fn tgz_contents(tgz: &Path) -> (BTreeSet<String>, serde_json::Value) {
        let list = Command::new("tar").arg("-tzf").arg(tgz).output().unwrap();
        assert!(list.status.success());
        let files = String::from_utf8_lossy(&list.stdout)
            .lines()
            .map(|l| l.trim_start_matches("package/").to_string())
            .filter(|l| !l.is_empty() && !l.ends_with('/'))
            .collect();
        let manifest = Command::new("tar")
            .arg("-xzOf")
            .arg(tgz)
            .arg("package/package.json")
            .output()
            .unwrap();
        assert!(manifest.status.success());
        (files, serde_json::from_slice(&manifest.stdout).unwrap())
    }

    #[test]
    fn assembles_exactly_the_expected_files() {
        let (_dir, opts) = fixture();
        let a = assemble(&opts).unwrap();
        assert!(a.tgz.is_absolute());
        assert_eq!(a.version, opts.workspace_version);
        let (files, manifest) = tgz_contents(&a.tgz);
        let want: BTreeSet<String> = FIXED_FILES
            .iter()
            .chain(NATIVE_FILES.iter())
            .map(|s| s.to_string())
            .collect();
        assert_eq!(files, want);
        assert_eq!(manifest["buildCommit"], SHA);
        assert_eq!(manifest["version"], opts.workspace_version.as_str());
        for key in ["engines", "os", "cpu", "scripts", "dependencies"] {
            assert!(manifest.get(key).is_none(), "{key}");
        }
    }

    #[test]
    fn a_missing_executable_is_named() {
        let (_dir, opts) = fixture();
        std::fs::remove_file(opts.native.join("linux-arm64").join("alweice-hub")).unwrap();
        let err = assemble(&opts).unwrap_err();
        assert!(err.contains("native/linux-arm64/alweice-hub"), "{err}");
        assert!(!err.contains("linux-x64"), "{err}");
    }

    #[test]
    fn allow_missing_packs_what_is_there() {
        let (_dir, mut opts) = fixture();
        std::fs::remove_file(opts.native.join("linux-arm64").join("alweice-hub")).unwrap();
        opts.allow_missing = true;
        let a = assemble(&opts).unwrap();
        let (files, _) = tgz_contents(&a.tgz);
        assert!(!files.contains("native/linux-arm64/alweice-hub"));
        assert!(files.contains("native/linux-x64/alweice-hub"));
    }

    #[test]
    fn an_extra_file_is_named() {
        let (_dir, opts) = fixture();
        std::fs::write(opts.native.join("linux-x64").join("debug.pdb"), b"").unwrap();
        let err = assemble(&opts).unwrap_err();
        assert!(
            err.contains("unexpected: native/linux-x64/debug.pdb"),
            "{err}"
        );
    }

    #[test]
    fn an_extra_folder_is_named() {
        let (_dir, opts) = fixture();
        std::fs::create_dir_all(opts.native.join("win32-x64").join("deps")).unwrap();
        let err = assemble(&opts).unwrap_err();
        assert!(err.contains("native/win32-x64/deps"), "{err}");
    }

    #[test]
    fn version_must_match_the_workspace() {
        let (_dir, mut opts) = fixture();
        opts.workspace_version = "9.9.9".to_string();
        let err = assemble(&opts).unwrap_err();
        assert!(err.contains("9.9.9"), "{err}");
        assert!(err.contains("npm/package.json has version"), "{err}");
    }

    #[test]
    fn package_version_overrides_the_version() {
        let (_dir, mut opts) = fixture();
        opts.package_version = Some("9.9.9-smoke.1".to_string());
        let a = assemble(&opts).unwrap();
        assert_eq!(a.version, "9.9.9-smoke.1");
        let (_, manifest) = tgz_contents(&a.tgz);
        assert_eq!(manifest["version"], "9.9.9-smoke.1");
    }

    #[test]
    fn a_relative_out_folder_works() {
        let (_dir, mut opts) = fixture();
        // Under the target folder, so a relative path from the working folder reaches it.
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| repo_root().join("target"));
        std::fs::create_dir_all(&target).unwrap();
        let base = tempfile::tempdir_in(&target).unwrap();
        let cwd = std::env::current_dir().unwrap();
        opts.out = relative_from(&cwd, base.path());
        assert!(opts.out.is_relative(), "{}", opts.out.display());
        let a = assemble(&opts).unwrap();
        assert!(
            a.tgz.is_absolute() && a.tgz.is_file(),
            "{}",
            a.tgz.display()
        );
        assert_eq!(
            std::fs::canonicalize(a.tgz.parent().unwrap()).unwrap(),
            std::fs::canonicalize(base.path()).unwrap()
        );
    }

    /// `to` as a path relative to `from` (both absolute, same drive).
    fn relative_from(from: &Path, to: &Path) -> PathBuf {
        let from: Vec<_> = from.components().collect();
        let to: Vec<_> = to.components().collect();
        let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
        let mut rel = PathBuf::new();
        for _ in common..from.len() {
            rel.push("..");
        }
        for c in &to[common..] {
            rel.push(c);
        }
        rel
    }

    #[test]
    fn a_bad_commit_is_refused() {
        let (_dir, mut opts) = fixture();
        opts.commit = "HEAD".to_string();
        assert!(assemble(&opts).unwrap_err().contains("40-digit"));
    }
}
