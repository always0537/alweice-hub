use super::*;

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn alike_by_name_and_size() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    assert!(!are_alike(&a, &a));
    for root in [&a, &b] {
        write(root, "plugin.json", "{}");
        write(root, "skills/a/SKILL.md", "one");
    }
    assert!(are_alike(&a, &b));
    write(&b, "skills/a/SKILL.md", "two");
    assert!(are_alike(&a, &b));
    write(&b, "skills/a/SKILL.md", "three");
    assert!(!are_alike(&a, &b));
    write(&b, "skills/a/SKILL.md", "one");
    write(&b, "skills/b.md", "");
    assert!(!are_alike(&a, &b));
    assert!(!are_alike(&b, &a));
}

#[test]
fn deletes_one_and_sweeps_what_was_left() {
    let dir = tempfile::tempdir().unwrap();
    let backups = Backups {
        root: dir.path().join("backup"),
    };
    backups.sweep();
    let (jira, anc) = (backups.of("01A", "jira"), backups.of("01A", "anc"));
    delete(&jira).unwrap();
    write(&jira, "x", "x");
    write(&anc, "x", "x");
    write(&beside(&anc), "x", "x");
    assert!(is_there(&jira));
    delete(&jira).unwrap();
    assert!(!is_there(&jira));
    assert_eq!(children(&backups.root.join("01A")).unwrap().len(), 2);
    backups.sweep();
    assert_eq!(children(&backups.root.join("01A")).unwrap(), ["anc"]);
}
