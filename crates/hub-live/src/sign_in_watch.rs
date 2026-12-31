use std::future::{Future, pending};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, Interval, MissedTickBehavior};

use hub_base::AuthState;
use hub_base::clock::Clock;

#[cfg(test)]
mod tests;

pub const SIGNED_OUT: u16 = 4401;

pub const LOCKED: u16 = 4423;

pub const AWAY: u16 = 1001;

pub struct SignInWatch {
    closing: watch::Receiver<bool>,
    browser: Option<Browser>,
}

impl SignInWatch {
    pub fn new(
        auth: &AuthState,
        clock: Arc<dyn Clock>,
        sign_in: Option<String>,
        closing: watch::Receiver<bool>,
        every: Duration,
    ) -> SignInWatch {
        SignInWatch {
            closing,
            browser: sign_in.map(|id_hash| Browser::new(auth, clock, id_hash, every)),
        }
    }

    pub async fn ended(&mut self) -> u16 {
        let browser = async {
            match &mut self.browser {
                Some(browser) => browser.ended().await,
                None => pending().await,
            }
        };
        tokio::select! {
            _ = self.closing.wait_for(|closing| *closing) => AWAY,
            code = browser => code,
        }
    }
}

type Check = Pin<Box<dyn Future<Output = Result<Option<u16>, String>> + Send>>;

struct Browser {
    auth: AuthState,
    clock: Arc<dyn Clock>,
    id_hash: String,
    lock_after: i64,
    lock_changes: watch::Receiver<u64>,
    tick: Interval,
    watch_due: bool,
    check: Option<Check>,
}

impl Browser {
    fn new(auth: &AuthState, clock: Arc<dyn Clock>, id_hash: String, every: Duration) -> Browser {
        let mut tick = tokio::time::interval_at(Instant::now() + every, every);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut browser = Browser {
            auth: auth.clone(),
            clock,
            id_hash,
            lock_after: auth.lock_after_secs(),
            lock_changes: auth.locks.subscribe(),
            tick,
            watch_due: true,
            check: None,
        };
        browser.begin_check();
        browser
    }

    fn begin_check(&mut self) {
        self.check = Some(Box::pin(check(
            self.auth.clone(),
            self.clock.clone(),
            self.id_hash.clone(),
            self.lock_after,
        )));
    }

    async fn ended(&mut self) -> u16 {
        loop {
            if let Some(check) = &mut self.check {
                let found = check.await;
                self.check = None;
                match found {
                    Ok(Some(code)) => return code,
                    Ok(None) => {}
                    Err(e) => {
                        self.auth.log.error(&format!("Cannot check a sign-in: {e}"));
                        self.watch_due = false;
                    }
                }
            }
            let due = self.auth.locks.deadline(&self.id_hash, self.lock_after);
            tokio::select! {
                _ = self.lock_changes.changed() => {}
                () = lock_due(&*self.clock, due), if self.watch_due => {}
                _ = self.tick.tick() => self.watch_due = true,
            }
            self.begin_check();
        }
    }
}

async fn check(
    auth: AuthState,
    clock: Arc<dyn Clock>,
    id_hash: String,
    lock_after: i64,
) -> Result<Option<u16>, String> {
    let is_locked = auth.locks.is_locked(&id_hash, clock.now(), lock_after);
    let is_alive = auth.sign_in_alive(&id_hash).await?;
    Ok(match (is_alive, is_locked) {
        (false, _) => Some(SIGNED_OUT),
        (true, true) => Some(LOCKED),
        (true, false) => None,
    })
}

async fn lock_due(clock: &dyn Clock, deadline: Option<i64>) {
    let Some(at) = deadline else {
        return pending().await;
    };
    if let Ok(secs @ 1..) = u64::try_from(at - clock.now()) {
        tokio::time::sleep(Duration::from_secs(secs)).await;
    }
}
