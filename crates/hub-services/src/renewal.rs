//! Renewing a sign-in: the service takes back a refresh token once it was used, so what comes for
//! it must never get lost.

use std::collections::HashMap;
use std::mem;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout, timeout_at};

use crate::errors::{Reason, ServiceError, SignInError};
use crate::oauth::NoTokens;
use crate::secret::Secret;
use crate::services::{Services, Slot, lock};
use crate::store::{self, SignIn};

/// An access token that ends within this many seconds is replaced before it is used.
const SOON_SECS: i64 = 5 * 60;

/// How often one nobody uses is renewed: some services end a refresh token after a while.
const RENEW_SECS: i64 = 24 * 60 * 60;

type Outcome = Result<(), ServiceError>;

/// The renewals under way, by the access token each replaces.
pub(crate) type Renewals = HashMap<Secret, watch::Receiver<Option<Outcome>>>;

/// How many requests for tokens are under way, and whether more may start.
#[derive(Debug, Default)]
pub(crate) struct Exchanges {
    under_way: usize,
    stopping: bool,
}

/// A request for tokens; while it is there, the Hub waits a little before it stops.
pub(crate) struct Exchange<'a>(&'a watch::Sender<Exchanges>);

impl Drop for Exchange<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|exchanges| exchanges.under_way -= 1);
    }
}

impl SignIn {
    /// Without a refresh token there is no other to be had.
    pub(crate) fn ends_soon(&self, now: i64) -> bool {
        self.refresh_token.is_some() && self.expires_at.is_some_and(|at| at - now < SOON_SECS)
    }

    fn is_due(&self, now: i64) -> bool {
        self.refresh_token.is_some() && self.renewed_at.is_none_or(|at| now - at >= RENEW_SECS)
    }
}

impl Services {
    /// Notes that tokens are asked for; `None` once the Hub stops.
    pub(crate) fn exchange_starts(&self) -> Option<Exchange<'_>> {
        let started = self.0.exchanges.send_if_modified(|exchanges| {
            exchanges.under_way += usize::from(!exchanges.stopping);
            !exchanges.stopping
        });
        started.then(|| Exchange(&self.0.exchanges))
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.0.exchanges.borrow().stopping
    }

    /// Asks for no more tokens and waits until those asked for are kept, but not for long. Calls of
    /// tools are not waited for.
    pub async fn stop(&self) {
        self.0.exchanges.send_modify(|e| e.stopping = true);
        let mut exchanges = self.0.exchanges.subscribe();
        let none = exchanges.wait_for(|exchanges| exchanges.under_way == 0);
        let _ = timeout(self.0.limits.stop_wait, none).await;
    }

    /// Renews each sign-in once a day, until the Hub stops.
    pub(crate) async fn renew_daily(self) {
        let mut exchanges = self.0.exchanges.subscribe();
        loop {
            tokio::select! {
                _ = exchanges.wait_for(|exchanges| exchanges.stopping) => return,
                () = sleep(self.0.limits.tick) => {}
            }
            let now = self.0.clock.now();
            for slot in &self.0.slots {
                let due = slot.sign_in().filter(|sign_in| sign_in.is_due(now));
                if let Some(access) = due.and_then(|sign_in| sign_in.access_token) {
                    self.renewal(slot, &access);
                }
            }
        }
    }

    /// Waits until the access token `old` is replaced, at most until `deadline`: the renewal itself
    /// goes on, also when this is dropped.
    pub(crate) async fn renew(
        &self,
        slot: &Arc<Slot>,
        old: &Secret,
        deadline: Instant,
    ) -> Result<(), ServiceError> {
        let mut renewal = self.renewal(slot, old);
        let outcome = timeout_at(deadline, renewal.wait_for(Option::is_some)).await;
        match outcome {
            Ok(Ok(outcome)) => outcome.clone().unwrap_or(Ok(())),
            Ok(Err(_)) => Err(ServiceError::Unreachable(Reason::Failed)),
            Err(_) => Err(ServiceError::Unreachable(Reason::Timeout)),
        }
    }

    /// The renewal that replaces `old`, started when there is none.
    fn renewal(&self, slot: &Arc<Slot>, old: &Secret) -> watch::Receiver<Option<Outcome>> {
        let mut renewals = lock(&slot.renewals);
        // One without a sender ended in a panic.
        let known = renewals.get(old).filter(|r| r.has_changed().is_ok());
        if let Some(renewal) = known {
            return renewal.clone();
        }
        let (done, renewal) = watch::channel(None);
        renewals.insert(old.clone(), renewal.clone());
        let (services, slot, old) = (self.clone(), slot.clone(), old.clone());
        self.0.runtime.spawn(async move {
            let outcome = services.replace(&slot, &old).await;
            lock(&slot.renewals).remove(&old);
            done.send_replace(Some(outcome));
        });
        renewal
    }

    async fn replace(&self, slot: &Arc<Slot>, old: &Secret) -> Outcome {
        let _turn = slot.turn.lock().await;
        // Someone may have signed out, in or renewed it while this waited.
        if slot.leaving.load(Ordering::SeqCst) > 0 {
            return Err(ServiceError::NotConnected);
        }
        let sign_in = slot.sign_in().ok_or(ServiceError::NotConnected)?;
        if sign_in.access_token.ok_or(ServiceError::SignInAgain)? != *old {
            return Ok(());
        }
        let Some(refresh) = sign_in.refresh_token else {
            return Err(self.ended(slot, old, None).await);
        };
        let failed = ServiceError::Unreachable(Reason::Failed);
        let _exchange = self.exchange_starts().ok_or(failed.clone())?;
        let deadline = Instant::now() + self.0.limits.sign_in;
        let metadata = self.metadata(slot, deadline).await;
        let metadata = metadata.map_err(not_renewed)?;
        let client_id = sign_in.client_id;
        let fields = [
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh.0),
            ("client_id", &client_id),
            ("resource", &metadata.resource),
        ];
        let oauth = self.oauth(slot);
        let tokens = match oauth.tokens("renew", &metadata, &fields, deadline).await {
            Ok(tokens) => tokens,
            Err(NoTokens::Grant(_)) => return Err(self.ended(slot, old, None).await),
            Err(NoTokens::Client) => return Err(self.ended(slot, old, Some(client_id)).await),
            Err(NoTokens::Other(e)) => {
                // Perhaps the service moved its sign-in server.
                *lock(&slot.metadata) = None;
                return Err(not_renewed(e));
            }
        };
        let now = self.0.clock.now();
        let kept = self.change(slot, move |_, sign_in| {
            Ok(sign_in.map(|sign_in| SignIn {
                access_token: Some(tokens.access),
                expires_at: tokens.lasts.map(|secs| now.saturating_add(secs)),
                refresh_token: tokens.refresh.or(sign_in.refresh_token),
                renewed_at: Some(now),
                // The old access token may have been given up meanwhile.
                problem: None,
                ..sign_in
            }))
        });
        kept.await.map_err(|e| {
            self.internal(e);
            failed
        })
    }

    /// The service refused the access token `access`: gets another, or when `renewed` says that this
    /// is another already, ends the sign-in.
    pub(crate) async fn refused_sign_in(
        &self,
        slot: &Arc<Slot>,
        access: &Secret,
        renewed: &mut bool,
        deadline: Instant,
    ) -> Result<(), ServiceError> {
        if !mem::replace(renewed, true) {
            return self.renew(slot, access, deadline).await;
        }
        let name = &slot.service.name;
        let problem = format!(
            "{name} does not accept this sign-in any more. You have to sign in once more. Your tool \
             settings are kept."
        );
        Err(self.end(slot, access, problem, None).await)
    }

    /// The service gives no more tokens; `forgotten` when it does not know the Hub by this name.
    async fn ended(
        &self,
        slot: &Arc<Slot>,
        access: &Secret,
        forgotten: Option<String>,
    ) -> ServiceError {
        let name = &slot.service.name;
        let problem = format!(
            "Your sign-in to {name} has ended. You have to sign in once more. Your tool settings \
             are kept."
        );
        self.end(slot, access, problem, forgotten).await
    }

    /// Gives up the sign-in with `access`, unless there is another by now: only the user can get one
    /// that works.
    async fn end(
        &self,
        slot: &Arc<Slot>,
        access: &Secret,
        problem: String,
        forgotten: Option<String>,
    ) -> ServiceError {
        let (access, service) = (access.clone(), slot.service.id.clone());
        let ended = self.change(slot, move |c, sign_in| {
            if let Some(client_id) = forgotten {
                store::forget_client(c, &service, &client_id)?;
            }
            Ok(sign_in.map(|sign_in| {
                if sign_in.access_token.as_ref() != Some(&access) {
                    return sign_in;
                }
                SignIn {
                    access_token: None,
                    expires_at: None,
                    refresh_token: None,
                    problem: Some(problem),
                    ..sign_in
                }
            }))
        });
        if let Err(e) = ended.await {
            self.internal(e);
        }
        ServiceError::SignInAgain
    }
}

fn not_renewed(error: SignInError) -> ServiceError {
    ServiceError::Unreachable(match error {
        SignInError::Refused(why) => return ServiceError::Refused(why),
        SignInError::Unreachable(reason) => reason,
        SignInError::Unsupported => Reason::Garbled,
        _ => Reason::Failed,
    })
}
