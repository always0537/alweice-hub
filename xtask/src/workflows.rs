//! `cargo xtask check-workflows`: what the GitHub token may do in `.github/workflows/*.yml`.
//!
//! - Every workflow has top-level `permissions`, and none of them is `write`.
//! - A job may ask for `write` only where the release needs it: `contents: write` in
//!   `release.yml`'s `publish` (in the `release` environment), `pages: write` and
//!   `id-token: write` in `release.yml`'s `pages` (in the `github-pages` environment).
//!   Every other `write`, and `write-all` anywhere, fails.

use std::path::Path;

use yaml_rust2::{Yaml, YamlLoader};

use crate::repo_root;

/// `(file, job, scope, environment the job must be in)`.
const ALLOWED_WRITES: &[(&str, &str, &str, &str)] = &[
    ("release.yml", "publish", "contents", "release"),
    ("release.yml", "pages", "pages", "github-pages"),
    ("release.yml", "pages", "id-token", "github-pages"),
];

/// The scopes a `permissions` value gives `write` to; `*` for `write-all`.
fn writes(permissions: &Yaml) -> Vec<String> {
    match permissions {
        Yaml::String(s) if s == "write-all" => vec!["*".to_string()],
        Yaml::Hash(map) => map
            .iter()
            .filter(|(_, level)| level.as_str() == Some("write"))
            .map(|(scope, _)| scope.as_str().unwrap_or("?").to_string())
            .collect(),
        _ => Vec::new(),
    }
}

fn environment(job: &Yaml) -> Option<&str> {
    job["environment"]
        .as_str()
        .or_else(|| job["environment"]["name"].as_str())
}

/// The problems of one workflow; `file` is its file name.
pub fn check(file: &str, text: &str) -> Vec<String> {
    let docs = match YamlLoader::load_from_str(text) {
        Ok(docs) => docs,
        Err(e) => return vec![format!("{file}: not valid YAML: {e}")],
    };
    let Some(doc) = docs.first() else {
        return vec![format!("{file}: empty")];
    };
    let mut problems = Vec::new();
    match &doc["permissions"] {
        Yaml::BadValue => problems.push(format!("{file}: no top-level permissions")),
        top => {
            for scope in writes(top) {
                problems.push(format!("{file}: top-level permissions give {scope} write"));
            }
        }
    }
    if let Some(jobs) = doc["jobs"].as_hash() {
        for (name, job) in jobs {
            let name = name.as_str().unwrap_or("?");
            for scope in writes(&job["permissions"]) {
                let allowed = ALLOWED_WRITES
                    .iter()
                    .find(|(f, j, s, _)| *f == file && *j == name && *s == scope);
                match allowed {
                    None => problems.push(format!(
                        "{file}: job {name} has {scope} write; only release.yml's publish \
                         (contents) and pages (pages, id-token) may write"
                    )),
                    Some((_, _, _, env)) if environment(job) != Some(env) => {
                        problems.push(format!(
                            "{file}: job {name} has {scope} write outside the {env} environment"
                        ));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    problems
}

/// Checks every `*.yml` and `*.yaml` in `dir`.
pub fn check_dir(dir: &Path) -> Result<Vec<String>, String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("Cannot read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yml" || x == "yaml"))
        .collect();
    files.sort();
    let mut problems = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        problems.extend(check(&name, &text));
    }
    Ok(problems)
}

pub fn run() -> bool {
    let dir = repo_root().join(".github").join("workflows");
    match check_dir(&dir) {
        Ok(problems) if problems.is_empty() => {
            println!("check-workflows: ok");
            true
        }
        Ok(problems) => {
            for p in problems {
                eprintln!("check-workflows: {p}");
            }
            false
        }
        Err(e) => {
            eprintln!("check-workflows: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repo_s_workflows_pass() {
        let dir = repo_root().join(".github").join("workflows");
        assert!(dir.join("ci.yml").is_file());
        assert!(dir.join("release.yml").is_file());
        assert_eq!(check_dir(&dir).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn top_level_write_fails() {
        let text = "on: push\npermissions:\n  contents: write\njobs: {}\n";
        let problems = check("ci.yml", text);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("top-level permissions give contents write"));
        let problems = check("ci.yml", "on: push\npermissions: write-all\njobs: {}\n");
        assert_eq!(problems.len(), 1, "{problems:?}");
    }

    #[test]
    fn missing_top_level_permissions_fail() {
        let problems = check("ci.yml", "on: push\njobs: {}\n");
        assert_eq!(problems, ["ci.yml: no top-level permissions"]);
    }

    #[test]
    fn contents_write_outside_publish_fails() {
        let text = "on: push\npermissions:\n  contents: read\njobs:\n  build:\n    \
                    runs-on: x\n    permissions:\n      contents: write\n";
        let problems = check("release.yml", text);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("job build has contents write"));
        let problems = check("ci.yml", &text.replace("build", "publish"));
        assert_eq!(problems.len(), 1, "another file's publish: {problems:?}");
    }

    #[test]
    fn pages_write_outside_pages_fails() {
        let text = "on: push\npermissions:\n  contents: read\njobs:\n  publish:\n    \
                    environment: release\n    permissions:\n      pages: write\n      \
                    id-token: write\n";
        let problems = check("release.yml", text);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("job publish has pages write"));
        assert!(problems[1].contains("job publish has id-token write"));
    }

    #[test]
    fn allowed_writes_need_their_environment() {
        let ok = "on: push\npermissions:\n  contents: read\njobs:\n  publish:\n    \
                  environment: release\n    permissions:\n      contents: write\n  pages:\n    \
                  environment:\n      name: github-pages\n    permissions:\n      \
                  contents: read\n      pages: write\n      id-token: write\n";
        assert_eq!(check("release.yml", ok), Vec::<String>::new());
        let problems = check("release.yml", &ok.replace("    environment: release\n", ""));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("outside the release environment"));
    }

    #[test]
    fn job_write_all_fails() {
        let text = "on: push\npermissions: {}\njobs:\n  publish:\n    environment: release\n    \
                    permissions: write-all\n";
        let problems = check("release.yml", text);
        assert_eq!(problems.len(), 1, "{problems:?}");
    }
}
