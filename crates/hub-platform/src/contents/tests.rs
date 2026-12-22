use super::*;

const OLD: &[u8] = b"the old content, all of it";

struct Place {
    dir: tempfile::TempDir,
    target: std::path::PathBuf,
    copy: std::path::PathBuf,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let (target, copy) = (dir.path().join("a.txt"), dir.path().join("a.txt.copy"));
    fs::write(&target, OLD).unwrap();
    Place { dir, target, copy }
}

/// [`write_in_place`] with `write`, its copy at `p.copy`.
fn run(p: &Place, content: &[u8], write: WriteWith<'_>) -> io::Result<Replaced> {
    let unused = p.dir.path().join("unused");
    let paths = ReplacePaths {
        temp: &unused,
        aside: &unused,
        copy: &p.copy,
        far_copy: &unused,
    };
    let file = File::options()
        .read(true)
        .write(true)
        .open(&p.target)
        .unwrap();
    write_in_place(file, content, &paths, &|| true, write)
}

fn write_half(file: &mut File, content: &[u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&content[..content.len() / 2])?;
    Err(io::Error::from(io::ErrorKind::StorageFull))
}

#[test]
fn a_failed_write_is_put_back() {
    // Longer and shorter than the old content.
    for new in [&[b'n'; 100][..], b"new"] {
        let p = place();
        let mut writes = 0;
        let e = run(&p, new, &mut |file, content| {
            writes += 1;
            if writes == 1 {
                write_half(file, content)
            } else {
                write_whole(file, content)
            }
        })
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::StorageFull);
        assert_eq!(fs::read(&p.target).unwrap(), OLD);
        assert!(!p.copy.exists());
    }

    let p = place();
    let e = run(&p, b"new content", &mut write_half).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::StorageFull);
    assert_eq!(fs::read(&p.copy).unwrap(), OLD);
}

#[test]
fn a_shorter_content_leaves_no_tail() {
    let p = place();
    let done = run(&p, b"new", &mut write_whole).unwrap();
    assert_eq!(done, Replaced::Done);
    assert_eq!(fs::read(&p.target).unwrap(), b"new");
    assert!(!p.copy.exists());
}

#[cfg(unix)]
#[test]
fn the_copy_is_open_to_no_more_than_the_file() {
    use std::os::unix::fs::PermissionsExt;
    for mode in [0o600, 0o640, 0o755] {
        let p = place();
        fs::set_permissions(&p.target, fs::Permissions::from_mode(mode)).unwrap();
        let mut seen = None;
        run(&p, b"new", &mut |file, content| {
            seen = Some(fs::metadata(&p.copy)?.permissions().mode() & 0o7777);
            write_whole(file, content)
        })
        .unwrap();
        let seen = seen.unwrap();
        assert_eq!(seen & !mode, 0, "{seen:o} for {mode:o}");
    }
}

#[cfg(windows)]
#[test]
fn the_copy_is_open_to_nobody_else() {
    let p = place();
    run(&p, b"new", &mut |file, content| {
        assert_eq!(crate::testing::private_file_problem(&p.copy)?, None);
        write_whole(file, content)
    })
    .unwrap();
}
