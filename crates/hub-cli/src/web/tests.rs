use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::release::web_tarball;
use hub_client::testing::scripts::sha256sums;
use hub_platform::FakePlatform;

use super::*;
use crate::autostart;

struct Hub {
    _dir: tempfile::TempDir,
    p: FakePlatform,
    data: PathBuf,
    server: FakeRelease,
}

impl Hub {
    fn new() -> Hub {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        fs::create_dir_all(paths::bin_dir(&data)).unwrap();
        let server = FakeRelease::start();
        let version = version::current();
        let tarball = web_tarball(&version);
        server.put(&version, ARCHIVE, &tarball);
        let sums = sha256sums(&[(ARCHIVE, &tarball)]);
        server.put(&version, release::SUMS_FILE, sums.as_bytes());
        let p = FakePlatform::new(dir.path());
        Hub {
            _dir: dir,
            p,
            data,
            server,
        }
    }

    fn install(&self) -> Result<Installed, String> {
        let ctx = Ctx {
            platform: &self.p,
            data_dir: self.data.clone(),
            names: autostart::names(),
            no_systemd: false,
        };
        let base = self.server.base();
        install_with(&ctx, &|version, name, to| {
            release::download_from(&base, version, name, to)
        })
    }

    fn web(&self) -> PathBuf {
        paths::installed_web_dir(&self.data)
    }

    fn assert_refused(&self, why: &str) {
        assert_eq!(self.install(), Err(why.to_string()));
        assert_eq!(self.server.requests(), Vec::<String>::new());
        assert!(!self.web().exists());
    }
}

#[test]
fn a_core_of_another_version_is_refused() {
    let hub = Hub::new();
    let core = FakeRelease::start();
    let info = serde_json::json!({ "api": 1, "version": "0.0.9", "pid": 77 });
    core.put_file("/api/hub", info.to_string().as_bytes());
    let port = core.base().rsplit(':').next().unwrap().to_string();
    let started_at = hub_platform::FAKE_STARTED_AT;
    let recorded = format!(r#"{{"pid":77,"port":{port},"startedAt":{started_at}}}"#);
    fs::write(hub.data.join("core.json"), recorded).unwrap();
    fs::write(hub.data.join("token"), "tok").unwrap();
    hub.assert_refused(
        "This CLI and the running core are different versions; run alweice-hub restart first.",
    );
}

#[test]
fn an_installed_core_of_another_version_is_refused() {
    let hub = Hub::new();
    fs::write(paths::bin_dir(&hub.data).join("VERSION"), "0.0.1\n").unwrap();
    hub.assert_refused(&format!(
        "This CLI is {} but the installed Alweice Hub is 0.0.1; use the installed alweice-hub, or \
         run the install command again first.",
        version::current()
    ));
}

#[test]
fn an_older_web_app_is_replaced() {
    let hub = Hub::new();
    fs::create_dir_all(hub.web()).unwrap();
    for (name, text) in [
        ("index.html", "old"),
        ("old.js", "old"),
        ("version.txt", "0.0.1\n"),
    ] {
        fs::write(hub.web().join(name), text).unwrap();
    }
    assert_eq!(hub.install(), Ok(Installed::Now));
    assert_eq!(
        paths::installed_web(&hub.data),
        (true, Some(version::current()))
    );
    assert!(!hub.web().join("old.js").exists());
    assert!(hub.web().join("assets").join("x.js").is_file());
    let left: Vec<_> = fs::read_dir(paths::bin_dir(&hub.data))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(left, [hub.web()]);
}
