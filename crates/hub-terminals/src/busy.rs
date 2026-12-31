use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::terminals::Terminals;

pub(crate) const EVERY: Duration = Duration::from_secs(1);

pub(crate) fn follow(
    terminals: &Arc<Terminals>,
    every: Duration,
    closing: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(look_until_closing(
        Arc::downgrade(terminals),
        every,
        closing,
    ))
}

async fn look_until_closing(
    terminals: Weak<Terminals>,
    every: Duration,
    mut closing: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            () = tokio::time::sleep(every) => {}
            _ = closing.wait_for(|closing| *closing) => return,
        }
        let Some(terminals) = terminals.upgrade() else {
            return;
        };
        if terminals.is_any_running() {
            let _ = tokio::task::spawn_blocking(move || terminals.look_at_programs()).await;
        }
    }
}

#[cfg(test)]
mod tests;
