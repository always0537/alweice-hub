use super::*;

/// The first line of `cargo nextest --version`, printed by 0.9.154 on Windows.
const PRINTED: &str = "cargo-nextest 0.9.154 (9849ad241 2026-12-14)";

const INSTALL: &str = "install it with: cargo install cargo-nextest --locked --version 0.9.154";

fn env(threads: Option<&str>, processors: usize, ci: bool) -> Env {
    Env {
        threads: threads.map(OsString::from),
        processors,
        ci,
    }
}

#[test]
fn nextest_missing() {
    let missing = Err(format!("cargo-nextest is not installed; {INSTALL}"));
    assert_eq!(check_version(None), missing);
    for unreadable in [
        "",
        "cargo-nextest",
        "cargo-nextest unknown",
        "cargo 1.100.1",
    ] {
        assert_eq!(check_version(Some(unreadable)), missing, "{unreadable:?}");
    }
}

#[test]
fn nextest_version_must_match() {
    let printed = format!("{PRINTED}\nrelease: 0.9.154\nhost: x86_64-pc-windows-msvc\n");
    assert_eq!(check_version(Some(&printed)), Ok(()));
    for other in ["0.9.153", "0.9.155", "0.10.0"] {
        assert_eq!(
            check_version(Some(&PRINTED.replace("0.9.154", other))),
            Err(format!(
                "cargo-nextest {other} found, 0.9.154 needed; {INSTALL}"
            ))
        );
    }
}

#[test]
fn nextest_version_is_the_same_everywhere() {
    let config = std::fs::read_to_string(crate::repo_root().join(".config/nextest.toml")).unwrap();
    let required = format!("nextest-version = {{ required = \"{NEXTEST_VERSION}\" }}");
    assert!(config.lines().any(|line| line == required), "{config}");

    let ci = std::fs::read_to_string(crate::repo_root().join(".github/workflows/ci.yml")).unwrap();
    let installed: Vec<_> = ci
        .lines()
        .filter_map(|line| line.trim().strip_prefix("tool: cargo-nextest@"))
        .collect();
    assert!(!installed.is_empty());
    assert!(
        installed.iter().all(|version| *version == NEXTEST_VERSION),
        "{installed:?}"
    );
}

#[test]
fn threads_default_half_locally_all_on_ci() {
    for (processors, half) in [(12, 6), (1, 1), (3, 1)] {
        assert_eq!(
            threads(&env(None, processors, false)),
            Ok(Threads {
                count: half,
                source: Source::Half
            })
        );
        assert_eq!(
            threads(&env(None, processors, true)),
            Ok(Threads {
                count: processors,
                source: Source::AllOnCi
            })
        );
    }
}

#[test]
fn threads_from_the_variable() {
    for ci in [false, true] {
        for (value, count) in [("1", 1), ("12", 12)] {
            assert_eq!(
                threads(&env(Some(value), 12, ci)),
                Ok(Threads {
                    count,
                    source: Source::Variable
                })
            );
        }
    }
}

#[test]
fn threads_rejects_bad_values() {
    for value in ["0", "13", "-1", "+4", "abc", "1.5", "", " 4", "4 "] {
        assert_eq!(
            threads(&env(Some(value), 12, false)),
            Err(format!(
                "HUB_TEST_THREADS={value}: must be a whole number from 1 to 12"
            ))
        );
    }
}

#[test]
fn threads_line() {
    let line = |step: &str, threads: Option<&str>, processors, ci| {
        let env = env(threads, processors, ci);
        super::threads_line(step, &super::threads(&env).unwrap(), processors)
    };
    assert_eq!(
        line("rust tests", None, 12, false),
        "rust tests: 6 at a time (half of 12 logical processors; set HUB_TEST_THREADS to change)"
    );
    assert_eq!(
        line("rust tests", None, 4, true),
        "rust tests: 4 at a time (all 4 logical processors on CI; set HUB_TEST_THREADS to change)"
    );
    assert_eq!(
        line("rust tests", Some("8"), 12, false),
        "rust tests: 8 at a time (HUB_TEST_THREADS=8)"
    );
    assert_eq!(
        line("rust tests (real OS)", None, 4, true),
        "rust tests (real OS): 4 at a time (all 4 logical processors on CI; set HUB_TEST_THREADS to change)"
    );
}
