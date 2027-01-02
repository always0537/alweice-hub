mod changes;
mod ci;
mod dist;
mod e2e;
mod e2e_imports;
mod e2e_report;
mod empty_binaries;
mod hakari;
mod junit;
mod kinds;
mod layers;
mod licenses;
mod nextest;
mod platform;
mod release;
mod rust_report;
mod scripts;
mod slowest;
mod smoke;
mod tags;
mod version;
mod warm;
mod web_tarball;
mod workflows;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask <command>

  ci [--all]      Run every check: fmt, clippy, tests, check-hakari, check-release-features,
                  check-licenses, check-layers, check-tags, check-platform, check-kinds,
                  check-cli-core, check-versions, check-workflows, check-e2e-imports, web build and tests. Only
                  the tests the changes since HUB_TEST_BASE (default: the merge-base with origin/master)
                  affect; --all or HUB_TEST_ALL=1 runs every test. HUB_TEST_OS_ONLY=1 keeps of
                  the selected tests only those of hub-platform and those that run the built
                  executable, unless everything is selected; clippy and the check-* steps stay
  changes [--github-output]
                  Print which tests the changes since HUB_TEST_BASE (default: the merge-base with
                  origin/master) select; --github-output also writes e2e= and real_os= to
                  GITHUB_OUTPUT
  check-hakari    Check that crates/workspace-hack is what cargo-hakari writes now, and that every
                  crate depends on it (skipped without cargo-hakari, except on CI)
  check-release-features
                  Check that the third-party features of the release build are the ones in
                  xtask/release-features.txt, and that no feature for tests is on in it
  check-licenses  Check that crates/hub-cli/THIRD-PARTY-LICENSES.txt is what `licenses` writes now:
                  the licenses of everything in the released executables
  licenses        Write that file; fails on a license nobody allowed yet or one without its text
  check-layers    Check that the crates of the core depend on each other only along the edges in
                  xtask/src/layers.rs
  check-tags      Check that every test file of the core and the CLI says in its crate's
                  tests/tags.toml which crates it uses
  check-platform  Check that OS-specific code stays in hub-platform (integration tests in
                  crates/*/tests/, tests.rs files and build.rs are not checked)
  check-kinds     Check that only the agent adapters name an agent kind, and only the git
                  hosts themselves a git host
  check-cli-core  Check that the CLI uses hub-core only in serve.rs and password.rs, and
                  hub_core::config in config.rs, install.rs and uninstall.rs
  check-versions  Check that the Cargo workspace and web/package.json have the same version
  check-workflows Check that only release.yml's publish and pages jobs may write with the
                  GitHub token
  check-e2e-imports
                  Check that every web/e2e/*.spec.ts takes test from ./helpers, not
                  @playwright/test (each Playwright worker has its own core)
  dist [--debug]  Build the web app and the executable into target/release (or target/debug),
                  with the web app in alweice-web/ next to the executable
  e2e [--workers N] [--all]
                  dist --debug, then the Playwright tests against N cores (default 1), one
                  for each Playwright worker, each on a temporary data folder and a free port;
                  only when the changes affect them, as in ci, or with --all or HUB_TEST_ALL=1
  real-os [--all] The Rust tests that change real OS settings (#[ignore]), with cargo-nextest;
                  set HUB_TEST_REAL_OS=1 or they do nothing. Only the ones the changes affect,
                  as in ci; --all or HUB_TEST_ALL=1 runs them all
  smoke-scan      dist --debug, then `agent scan --json` against a core on a temporary data
                  folder and port 7801, with this machine's real home folder and PATH
  warm            Build, without running anything, what ci and e2e compile (for CI's Rust
                  cache)

Release (used by .github/workflows/release.yml; versions are x.y.z, without v):
  render-scripts --version <x.y.z> --base <url> --out <folder> [--no-main]
                  The install scripts of a release, from scripts/*.in (--no-main: only the
                  functions, for tests)
  web-tarball --version <x.y.z> --out <file>
                  alweice-web.tar.gz from the built web/dist, with version.txt
  release verify --tag <vX.Y.Z>
                  The tag's form, and that it equals the workspace and web/package.json
  release only-new-version --since <commit>
                  true when nothing but the version changed since the commit, else false
  release is-latest --version <x.y.z> --published-json <file>
                  true when larger than every published vX.Y.Z Release (gh release list
                  --json tagName), else false
  release sha256sums <folder>
                  SHA256SUMS of the files in the folder (not SHA256SUMS or
                  SHA256SUMS.sig), on stdout
  release sign --version <x.y.z> <SHA256SUMS>
                  SHA256SUMS.sig on stdout: signs with the Ed25519 key in UPDATE_SIGNING_KEY
                  (PKCS#8 PEM), then checks the signature with hub-client's built-in public
                  key
  release pages-site --scripts <folder> --out <folder> --version <x.y.z>
                  The GitHub Pages site: the two scripts, an index.html and latest.json
                  (the version, for the update check)
  release smoke <executable> --version <x.y.z>
                  --version, serve --port 0 and GET /api/auth/state on a temporary data
                  folder; on Windows also the consoleAllocationPolicy manifest entry
";

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the repo root")
        .to_path_buf()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ok = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["ci"] => ci::run(false),
        ["ci", "--all"] => ci::run(true),
        ["changes"] => changes::run(false),
        ["changes", "--github-output"] => changes::run(true),
        ["check-hakari"] => hakari::run(nextest::Env::read().ci),
        ["check-release-features"] => hakari::run_release_features(),
        ["check-layers"] => layers::run(),
        ["check-licenses"] => licenses::check(),
        ["licenses"] => licenses::write(),
        ["check-tags"] => tags::run(),
        ["check-platform"] => platform::run(),
        ["check-kinds"] => kinds::run_kinds(),
        ["check-cli-core"] => kinds::run_cli_core(),
        ["check-versions"] => version::run_check_versions(),
        ["check-workflows"] => workflows::run(),
        ["check-e2e-imports"] => e2e_imports::run(),
        ["real-os"] => ci::run_real_os(false),
        ["real-os", "--all"] => ci::run_real_os(true),
        ["smoke-scan"] => smoke::run(),
        ["warm"] => warm::run(),
        ["dist"] => dist::run(false, false),
        ["dist", "--debug"] => dist::run(true, false),
        ["e2e", ..] => {
            let parsed = changes::take_all(&args[1..])
                .and_then(|(all, rest)| Some((e2e::parse_args(&rest)?, all)));
            match parsed {
                Some((workers, all)) => e2e::run(workers, all),
                None => {
                    eprint!("{USAGE}");
                    false
                }
            }
        }
        ["render-scripts", ..] => scripts::run(&args[1..]),
        ["release", ..] => release::run(&args[1..]),
        ["web-tarball", ..] => web_tarball::run(&args[1..]),
        _ => {
            eprint!("{USAGE}");
            false
        }
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
