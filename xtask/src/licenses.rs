use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::changes::{array, output_of, string};
use crate::ci::cargo_command;
use crate::repo_root;

const LIST: &str = "crates/hub-cli/THIRD-PARTY-LICENSES.txt";

const TARGETS: &[&str] = &[
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
];

const ALLOWED: &[&str] = &[
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "CDLA-Permissive-2.0",
    "ISC",
    "LLVM-exception",
    "MIT",
    "MIT-0",
    // Also asks where to get the source code: the list has the address of each package.
    "MPL-2.0",
    "Unlicense",
    "Zlib",
];

const APACHE: &str = include_str!("../licenses/Apache-2.0.txt");

const MISSING: &[(&str, &str)] = &[("selectors", include_str!("../licenses/MPL-2.0.txt"))];

struct Other {
    name: &'static str,
    license: &'static str,
    source: &'static str,
    text: &'static str,
}

const OTHERS: &[Other] = &[
    Other {
        name: "Claude Agent SDK for Python (parts of it, ported to Rust)",
        license: "MIT",
        source: "https://github.com/anthropics/claude-agent-sdk-python",
        text: include_str!("../licenses/claude-agent-sdk.txt"),
    },
    Other {
        name: "musl libc (in the executables for Linux)",
        license: "MIT",
        source: "https://musl.libc.org",
        text: include_str!("../licenses/musl.txt"),
    },
];

struct Package {
    name: String,
    version: String,
    license: String,
    folder: PathBuf,
}

#[derive(Default)]
struct Texts {
    numbers: HashMap<String, usize>,
    texts: Vec<String>,
}

impl Texts {
    fn number_of(&mut self, text: &str) -> usize {
        let text = clean(text);
        let words = words_of(&text);
        *self.numbers.entry(words).or_insert_with(|| {
            self.texts.push(text);
            self.texts.len()
        })
    }
}

pub fn write() -> bool {
    let written = list().and_then(|list| {
        fs::write(repo_root().join(LIST), list).map_err(|e| format!("cannot write {LIST}: {e}"))
    });
    match written {
        Ok(()) => {
            println!("licenses: wrote {LIST}");
            true
        }
        Err(e) => {
            eprintln!("licenses: {e}");
            false
        }
    }
}

pub fn check() -> bool {
    let compared = list().and_then(|list| {
        let kept = fs::read_to_string(repo_root().join(LIST))
            .map_err(|e| format!("cannot read {LIST}: {e}"))?;
        match first_difference(&clean(&kept), &clean(&list)) {
            None => Ok(()),
            Some(difference) => Err(format!(
                "{LIST} is out of date; run cargo xtask licenses\n{difference}"
            )),
        }
    });
    match compared {
        Ok(()) => {
            println!("check-licenses: ok");
            true
        }
        Err(e) => {
            eprintln!("check-licenses: {e}");
            false
        }
    }
}

fn first_difference(kept: &str, now: &str) -> Option<String> {
    let (mut kept, mut now) = (kept.lines(), now.lines());
    let mut number = 0;
    loop {
        number += 1;
        match (kept.next(), now.next()) {
            (None, None) => return None,
            (a, b) if a == b => {}
            (a, b) => {
                return Some(format!(
                    "line {number}:\n- {}\n+ {}",
                    a.unwrap_or_default(),
                    b.unwrap_or_default()
                ));
            }
        }
    }
}

fn list() -> Result<String, String> {
    let root = repo_root();
    let metadata = output_of(
        "cargo metadata",
        cargo_command()
            .args(["metadata", "--format-version", "1", "--locked"])
            .args(TARGETS.iter().flat_map(|t| ["--filter-platform", t]))
            .current_dir(&root),
    )?;
    let metadata: Value =
        serde_json::from_str(&metadata).map_err(|e| format!("cargo metadata: not JSON: {e}"))?;
    let hub = fs::read_to_string(root.join("LICENSE"))
        .map_err(|e| format!("cannot read LICENSE: {e}"))?;
    describe(
        &hub,
        &packages(&metadata, &tree(&root)?)?,
        &rust_page(&root)?,
    )
}

/// The metadata cannot tell: it also has what only tests and features that are off need.
fn tree(root: &Path) -> Result<String, String> {
    output_of(
        "cargo tree",
        cargo_command()
            .args(["tree", "-p", "hub-cli", "--locked"])
            .args(["-e", "normal,no-proc-macro"])
            .args(TARGETS.iter().flat_map(|t| ["--target", t]))
            .args(["--prefix", "none", "-f", "{p}"])
            .current_dir(root),
    )
}

fn rust_page(root: &Path) -> Result<String, String> {
    let sysroot = output_of(
        "rustc",
        Command::new("rustc")
            .args(["--print", "sysroot"])
            .current_dir(root),
    )?;
    let page = Path::new(sysroot.trim()).join("share/doc/rust/COPYRIGHT-library.html");
    fs::read_to_string(&page).map_err(|e| {
        format!(
            "cannot read the licenses of the standard library at {}: {e}",
            page.display()
        )
    })
}

/// The lines of `tree` look like `name v1.2.3 (*)`.
fn packages(metadata: &Value, tree: &str) -> Result<Vec<Package>, String> {
    let in_tree: HashSet<_> = tree
        .lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            Some((words.next()?, words.next()?.strip_prefix('v')?))
        })
        .collect();
    let mut found = Vec::new();
    for (i, package) in array(metadata, "packages", "")?.iter().enumerate() {
        let at = format!("packages[{i}].");
        // Our own crates have no source.
        let is_published = package["source"].is_string();
        let id = (
            string(package, "name", &at)?,
            string(package, "version", &at)?,
        );
        if is_published && in_tree.contains(&id) {
            found.push(read_package(package, &at)?);
        }
    }
    found.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(found)
}

fn read_package(package: &Value, at: &str) -> Result<Package, String> {
    let name = string(package, "name", at)?;
    let folder = Path::new(string(package, "manifest_path", at)?)
        .parent()
        .ok_or_else(|| format!("{name} has no folder"))?;
    Ok(Package {
        name: name.to_string(),
        version: string(package, "version", at)?.to_string(),
        license: string(package, "license", at)
            .map_err(|_| format!("{name} does not name its license"))?
            .to_string(),
        folder: folder.to_path_buf(),
    })
}

fn describe(hub: &str, packages: &[Package], rust_page: &str) -> Result<String, String> {
    let mut problems = Vec::new();
    let mut texts = Texts::default();
    let mut list = String::new();
    let mut add = |title: &str, license: &str, source: &str, numbers: &[usize]| {
        let numbers: Vec<_> = numbers.iter().map(usize::to_string).collect();
        writeln!(
            list,
            "{title}\n  License: {license}\n  Source code: {source}\n  Texts: {}\n",
            numbers.join(", ")
        )
        .expect("a string takes everything");
    };
    for other in OTHERS {
        let number = texts.number_of(other.text);
        add(other.name, other.license, other.source, &[number]);
    }
    for package in packages {
        let Package {
            name,
            version,
            license,
            ..
        } = package;
        let title = format!("{name} {version}");
        for unknown in words(license).filter(|word| !ALLOWED.contains(word)) {
            problems.push(format!("{title}: `{unknown}` is not allowed yet"));
        }
        let own = own_texts(package)?;
        if own.is_empty() {
            problems.push(format!("{title}: there is no text of `{license}`"));
        }
        let numbers: Vec<_> = own.iter().map(|text| texts.number_of(text)).collect();
        let source = format!("https://crates.io/crates/{name}/{version}");
        add(&title, license, &source, &numbers);
    }
    if !problems.is_empty() {
        return Err(format!(
            "licenses to look at, see \"Licenses of packages\" in AGENTS.md:\n{}",
            problems.join("\n")
        ));
    }

    let rust = page_text(rust_page, &mut texts)?;
    let mut result = format!(
        "{}\n\n\nThe alweice-hub executable is built from the open-source packages in this list. The\n\
         numbers after \"Texts\" lead to the texts of their licenses below. The web app has its\n\
         own list.\n\n\n{list}\n{rust}\n",
        clean(hub)
    );
    for (index, text) in texts.texts.iter().enumerate() {
        let line = "=".repeat(80);
        write!(result, "\n{line}\nText {}\n{line}\n\n{text}\n", index + 1)
            .expect("a string takes everything");
    }
    Ok(result)
}

fn page_text(page: &str, texts: &mut Texts) -> Result<String, String> {
    let (_, body) = page
        .split_once("<body>")
        .ok_or("the licenses of the standard library have no <body>")?;
    let mut lines = String::new();
    let mut rest = body;
    while let Some((before, after)) = rest.split_once("<pre>") {
        let (text, after) = after
            .split_once("</pre>")
            .ok_or("the licenses of the standard library have a <pre> without an end")?;
        lines.push_str(&without_tags(before));
        write!(lines, "\nText {}\n", texts.number_of(&without_tags(text)))
            .expect("a string takes everything");
        rest = after;
    }
    lines.push_str(&without_tags(rest));
    let lines: Vec<_> = lines
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    Ok(lines.join("\n").replace("\n📦", "\n\n📦"))
}

fn without_tags(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some((before, after)) = rest.split_once('<') {
        text.push_str(before);
        rest = after.split_once('>').map_or("", |(_, after)| after);
    }
    text.push_str(rest);
    [
        ("&#60;", "<"),
        ("&lt;", "<"),
        ("&#62;", ">"),
        ("&gt;", ">"),
        ("&#34;", "\""),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&#38;", "&"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text, |text, (from, to)| text.replace(from, to))
}

/// Older packages write `/` for `OR`.
fn words(license: &str) -> impl Iterator<Item = &str> {
    license
        .split(|c: char| c.is_whitespace() || "()/".contains(c))
        .filter(|word| !["", "OR", "AND", "WITH"].contains(word))
}

fn own_texts(package: &Package) -> Result<Vec<String>, String> {
    let mut texts = Vec::new();
    for file in license_files(&package.folder)? {
        let bytes = fs::read(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        texts.push(clean(&String::from_utf8_lossy(&bytes)));
    }
    if let Some((_, text)) = MISSING.iter().find(|(name, _)| *name == package.name) {
        texts.push(clean(text));
    }
    let has_apache = texts.iter().any(|text| has_words(text, APACHE_WORDS));
    if words(&package.license).any(|word| word == "Apache-2.0") && !has_apache {
        texts.push(clean(APACHE));
    }
    if !texts.iter().any(|text| is_license(text)) {
        texts.clear();
    }
    Ok(texts)
}

/// Git can also give our own copies the line ends of Windows.
fn clean(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end().to_string()
}

const APACHE_WORDS: &str = "terms and conditions for use, reproduction, and distribution";

fn is_license(text: &str) -> bool {
    [
        "software is provided",
        "software are provided",
        "a work made available under cc0",
        "community data license agreement",
        APACHE_WORDS,
    ]
    .iter()
    .any(|words| has_words(text, words))
}

fn has_words(text: &str, words: &str) -> bool {
    words_of(text).to_lowercase().contains(words)
}

fn words_of(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

fn license_files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    const STARTS: &[&str] = &["licen", "copying", "notice", "copyright", "unlicense"];
    let mut files = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(current) = folders.pop() {
        let is_top = current == folder;
        let is_for_licenses = !is_top && is_license_folder(&current);
        let entries = fs::read_dir(&current)
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(|e| format!("cannot read {}: {e}", current.display()))?;
        for entry in entries {
            let path = entry.path();
            let name = lower_name(&path);
            if path.is_dir() {
                if !is_top || ["src", "third_party"].contains(&&*name) || is_license_folder(&path) {
                    folders.push(path);
                }
            } else if !name.ends_with(".rs")
                && (is_for_licenses || STARTS.iter().any(|start| name.starts_with(start)))
            {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn is_license_folder(folder: &Path) -> bool {
    lower_name(folder)
        .trim_start_matches('.')
        .starts_with("licen")
}

#[cfg(test)]
mod tests;
