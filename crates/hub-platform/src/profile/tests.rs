use std::fs;
use std::path::Path;

use super::*;

struct Setup {
    _dir: tempfile::TempDir,
    home: PathBuf,
    data: PathBuf,
    bin: PathBuf,
}

fn setup(files: &[(&str, &str)]) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    for (name, contents) in files {
        fs::write(home.join(name), contents).unwrap();
    }
    let data = dir.path().join("data");
    let bin = data.join("bin");
    Setup {
        _dir: dir,
        home,
        data,
        bin,
    }
}

fn count(path: &Path, line: &str) -> usize {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| *l == line)
        .count()
}

#[test]
fn only_profile_and_bashrc_when_nothing_else_exists() {
    let s = setup(&[]);
    assert!(!contains(&s.bin, &s.data, &s.home));
    assert!(add(&s.bin, &s.data, &s.home).unwrap());
    let l = line(&s.data);
    assert_eq!(count(&s.home.join(".profile"), &l), 1);
    assert_eq!(count(&s.home.join(".bashrc"), &l), 1);
    for other in IF_PRESENT {
        assert!(!s.home.join(other).exists(), "{other} was created");
    }
    assert_eq!(
        fs::read_to_string(env_file(&s.data)).unwrap(),
        env_contents(&s.bin)
    );
    assert!(contains(&s.bin, &s.data, &s.home));
}

#[test]
fn existing_start_files_get_the_line_at_the_end() {
    for name in IF_PRESENT {
        let s = setup(&[(name, "export A=1"), (".profile", "# mine\n")]);
        add(&s.bin, &s.data, &s.home).unwrap();
        let l = line(&s.data);
        assert_eq!(
            fs::read_to_string(s.home.join(name)).unwrap(),
            format!("export A=1\n{l}\n"),
            "{name}"
        );
        assert_eq!(
            fs::read_to_string(s.home.join(".profile")).unwrap(),
            format!("# mine\n{l}\n")
        );
        assert_eq!(count(&s.home.join(".bashrc"), &l), 1);
    }
}

#[test]
fn adding_twice_adds_once() {
    let s = setup(&[(".bash_profile", ""), (".bash_login", ""), (".zshenv", "")]);
    assert!(add(&s.bin, &s.data, &s.home).unwrap());
    assert!(!add(&s.bin, &s.data, &s.home).unwrap());
    let l = line(&s.data);
    for name in ALWAYS.iter().chain(IF_PRESENT.iter()) {
        assert_eq!(count(&s.home.join(name), &l), 1, "{name}");
    }
}

#[test]
fn removing_deletes_only_the_marked_line_and_env() {
    let s = setup(&[(".profile", "a\nb\n"), (".bashrc", "c"), (".zshenv", "z\n")]);
    let other = s.data.with_file_name("other");
    add(&other.join("bin"), &other, &s.home).unwrap();
    add(&s.bin, &s.data, &s.home).unwrap();
    remove(&s.data, &s.home).unwrap();
    let other_line = line(&other);
    assert_eq!(
        fs::read_to_string(s.home.join(".profile")).unwrap(),
        format!("a\nb\n{other_line}\n")
    );
    assert_eq!(
        fs::read_to_string(s.home.join(".bashrc")).unwrap(),
        format!("c\n{other_line}\n")
    );
    assert_eq!(
        fs::read_to_string(s.home.join(".zshenv")).unwrap(),
        format!("z\n{other_line}\n")
    );
    assert!(!env_file(&s.data).exists());
    assert!(!contains(&s.bin, &s.data, &s.home));
    remove(&s.data, &s.home).unwrap();
}

#[cfg(unix)]
#[test]
fn the_line_and_env_quote_the_path() {
    let data = Path::new("/h/a \"b\" $c `d` \\e");
    assert_eq!(
        line(data),
        r#". "/h/a \"b\" \$c \`d\` \\e/env" # added by Alweice Hub"#
    );
    assert_eq!(
        env_contents(Path::new("/h/x y/bin")),
        "case \":$PATH:\" in *\":/h/x y/bin:\"*) ;; *) export PATH=\"/h/x y/bin:$PATH\" ;; esac\n"
    );
}

#[test]
fn a_path_step_that_fails_halfway_leaves_no_line() {
    let s = setup(&[(".bashrc", "# mine\n")]);
    let bashrc = s.home.join(".bashrc");
    let writable = fs::metadata(&bashrc).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&bashrc, read_only).unwrap();

    let failed = add(&s.bin, &s.data, &s.home);
    let halfway = count(&s.home.join(".profile"), &line(&s.data));
    let removed = remove(&s.data, &s.home);
    fs::set_permissions(&bashrc, writable).unwrap();
    assert!(failed.is_err());
    assert_eq!(halfway, 1);
    removed.unwrap();
    assert!(!contains(&s.bin, &s.data, &s.home));
    assert_eq!(fs::read_to_string(s.home.join(".profile")).unwrap(), "");
    assert_eq!(fs::read_to_string(&bashrc).unwrap(), "# mine\n");
    assert!(!env_file(&s.data).exists());
}
