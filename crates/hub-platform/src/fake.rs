//! A platform for tests: a home folder of the test's choosing, plain files, and a shutdown signal
//! the test triggers.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Notify;

use crate::common::{home_from, replace_file};
use crate::{Platform, ShutdownFuture};

#[derive(Default)]
struct Shutdown {
    triggered: AtomicBool,
    notify: Notify,
}

#[derive(Clone)]
pub struct FakePlatform {
    home: Option<PathBuf>,
    shutdown: Arc<Shutdown>,
}

impl FakePlatform {
    pub fn new(home: impl Into<PathBuf>) -> FakePlatform {
        FakePlatform {
            home: Some(home.into()),
            shutdown: Arc::default(),
        }
    }

    /// `home_dir` fails as when the home folder variable is missing.
    pub fn without_home() -> FakePlatform {
        FakePlatform {
            home: None,
            shutdown: Arc::default(),
        }
    }

    /// Completes every `wait_for_shutdown`, including later ones.
    pub fn trigger_shutdown(&self) {
        self.shutdown.triggered.store(true, Ordering::SeqCst);
        self.shutdown.notify.notify_waiters();
    }
}

impl Platform for FakePlatform {
    fn home_dir(&self) -> io::Result<PathBuf> {
        home_from(self.home.clone().map(PathBuf::into_os_string))
    }

    fn create_private_dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        replace_file(path, bytes, |tmp| File::create_new(tmp))
    }

    fn wait_for_shutdown(&self) -> ShutdownFuture {
        let shutdown = self.shutdown.clone();
        Box::pin(async move {
            loop {
                let notified = shutdown.notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if shutdown.triggered.load(Ordering::SeqCst) {
                    return Ok(());
                }
                notified.await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::tmp_leftovers;
    use std::time::Duration;

    #[test]
    fn home_is_what_the_test_gave() {
        assert_eq!(
            FakePlatform::new("/h").home_dir().unwrap(),
            PathBuf::from("/h")
        );
        assert_eq!(
            FakePlatform::without_home()
                .home_dir()
                .unwrap_err()
                .to_string(),
            "Cannot find the home folder."
        );
    }

    #[test]
    fn writes_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        let sub = dir.path().join("a").join("b");
        p.create_private_dir(&sub).unwrap();
        let f = sub.join("token");
        p.write_private_file(&f, b"one").unwrap();
        p.write_private_file(&f, b"two").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"two");
        assert!(tmp_leftovers(&sub).is_empty());
    }

    #[tokio::test]
    async fn shutdown_wakes_a_waiter_and_is_remembered() {
        let p = FakePlatform::new("/h");
        let waiting = p.wait_for_shutdown();
        let trigger = {
            let p = p.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                p.trigger_shutdown();
            }
        };
        let both = async { tokio::join!(waiting, trigger).0 };
        tokio::time::timeout(Duration::from_secs(5), both)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), p.wait_for_shutdown())
            .await
            .unwrap()
            .unwrap();
    }
}
