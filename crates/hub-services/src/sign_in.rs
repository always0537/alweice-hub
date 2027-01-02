use std::sync::Arc;

use hub_base::auth::same_secret;
use hub_base::random_secret;
use tokio::time::{Instant, timeout, timeout_at};

use crate::app::OwnApp;
use crate::errors::{Reason, SignInError, said};
use crate::oauth::{Metadata, NoTokens, OAuth, Tokens, sign_in_page};
use crate::secret::Secret;
use crate::services::{Leaving, Services, Slot, lock};
use crate::store::{self, SignIn};

/// A page of the web app: the sign-in cookie does not come along with a visit from another site.
const CALLBACK_PAGE: &str = "/services/callback";

const PENDING_SECS: i64 = 15 * 60;

#[derive(Default)]
pub(crate) struct Attempt {
    presses: u64,
    pub(crate) pending: Option<Pending>,
}

#[derive(Debug)]
pub(crate) struct Pending {
    pub(crate) state: Secret,
    pub(crate) verifier: Secret,
    pub(crate) redirect_uri: String,
    pub(crate) app: OwnApp,
    pub(crate) metadata: Metadata,
    pub(crate) id_hash: String,
    pub(crate) since: i64,
}

#[derive(Debug)]
pub(crate) enum Returned {
    Code(Secret),
    Error {
        code: String,
        description: Option<String>,
    },
}

impl Services {
    pub(crate) fn oauth<'a>(&'a self, slot: &'a Slot) -> OAuth<'a> {
        OAuth {
            service: &slot.service,
            log: &self.0.log,
        }
    }

    pub(crate) async fn connect(
        &self,
        slot: &Arc<Slot>,
        origin: &str,
        id_hash: String,
    ) -> Result<String, SignInError> {
        let own_app = slot.own_app()?;
        let (press, unreturned) = {
            let mut attempt = lock(&slot.attempt);
            attempt.presses += 1;
            (attempt.presses, attempt.pending.take())
        };
        let redirect_uri = format!("{origin}{CALLBACK_PAGE}");
        // A service that forgot the Hub says so on its own page and does not send the browser back.
        if let Some(last) = unreturned.filter(|last| last.redirect_uri == redirect_uri)
            && !slot.needs_app()
        {
            self.forget_client(slot, last.app.client_id).await?;
        }
        let deadline = Instant::now() + self.0.limits.sign_in;
        let metadata = self.oauth(slot).find(deadline).await?;
        *lock(&slot.metadata) = Some(metadata.clone());
        let app = match own_app {
            Some(app) => app,
            None => OwnApp {
                client_id: self
                    .registered(slot, &metadata, &redirect_uri, deadline)
                    .await?,
                client_secret: None,
            },
        };
        let (state, verifier) = (random_secret(), random_secret());
        let scopes = &slot.service.scopes;
        let url = sign_in_page(
            &metadata,
            scopes,
            &app.client_id,
            &redirect_uri,
            &state,
            &verifier,
        );
        let mut attempt = lock(&slot.attempt);
        if attempt.presses == press {
            attempt.pending = Some(Pending {
                state: Secret(state),
                verifier: Secret(verifier),
                redirect_uri,
                app,
                metadata,
                id_hash,
                since: self.0.clock.now(),
            });
        }
        Ok(url)
    }

    async fn registered(
        &self,
        slot: &Arc<Slot>,
        metadata: &Metadata,
        redirect_uri: &str,
        deadline: Instant,
    ) -> Result<String, SignInError> {
        let key = (slot.id.clone(), redirect_uri.to_string());
        let known = self.0.db.call(move |c| store::client(c, &key.0, &key.1));
        if let Some(id) = known.await.map_err(SignInError::Database)? {
            return Ok(id);
        }
        let oauth = self.oauth(slot);
        let id = oauth.register(metadata, redirect_uri, deadline).await?;
        let (slot, row) = (slot.clone(), (redirect_uri.to_string(), id.clone()));
        let saved = self.0.db.call(move |c| {
            let is_kept = !slot.is_removed();
            if is_kept {
                store::save_client(c, &slot.id, &row.0, &row.1)?;
            }
            Ok(is_kept)
        });
        let is_kept = saved.await.map_err(SignInError::Database)?;
        is_kept.then_some(id).ok_or(SignInError::Over)
    }

    pub(crate) fn returned(&self, state: &str, id_hash: &str) -> Option<(Arc<Slot>, Pending)> {
        let now = self.0.clock.now();
        self.slots().iter().find_map(|slot| {
            let mut attempt = lock(&slot.attempt);
            let pending = attempt.pending.take_if(|pending| {
                same_secret(&pending.state.0, state) && pending.id_hash == id_hash
            })?;
            (now - pending.since < PENDING_SECS).then(|| (slot.clone(), pending))
        })
    }

    pub(crate) async fn finish(
        &self,
        slot: &Arc<Slot>,
        pending: Pending,
        issuer: Option<&str>,
        returned: Returned,
    ) -> Result<(), SignInError> {
        if !pending.metadata.may_come_from(issuer) {
            return Err(SignInError::AnotherAddress);
        }
        let code = match returned {
            Returned::Code(code) => code,
            Returned::Error { code, .. } if code == "access_denied" => {
                return Err(SignInError::Cancelled);
            }
            Returned::Error { code, description } => {
                let why = said([description.as_deref(), Some(&code)]);
                return Err(SignInError::Refused(why.unwrap_or("error".to_string())));
            }
        };
        let (services, slot) = (self.clone(), slot.clone());
        let exchange = async move { services.exchange(&slot, pending, code).await };
        let exchange = self.0.runtime.spawn(exchange);
        match timeout(self.0.limits.callback, exchange).await {
            Ok(Ok(done)) => done,
            Ok(Err(e)) => Err(SignInError::Database(e.to_string())),
            Err(_) => Err(SignInError::Slow),
        }
    }

    async fn exchange(
        &self,
        slot: &Arc<Slot>,
        pending: Pending,
        code: Secret,
    ) -> Result<(), SignInError> {
        let _turn = slot.turn.lock().await;
        if slot.is_removed() {
            return Err(SignInError::Over);
        }
        let _exchange = self
            .exchange_starts()
            .ok_or(SignInError::Unreachable(Reason::Failed))?;
        let deadline = Instant::now() + self.0.limits.sign_in;
        let Pending { app, metadata, .. } = pending;
        let OwnApp {
            client_id,
            client_secret,
        } = app.clone();
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("code", &code.0),
            ("redirect_uri", &pending.redirect_uri),
            ("client_id", &client_id),
            ("code_verifier", &pending.verifier.0),
            ("resource", &metadata.resource),
        ];
        if let Some(secret) = &client_secret {
            fields.push(("client_secret", &secret.0));
        }
        let oauth = self.oauth(slot);
        match oauth.tokens("sign in", &metadata, &fields, deadline).await {
            Ok(tokens) => self.signed_in(slot, app, tokens, deadline).await,
            Err(NoTokens::Grant(why)) => Err(SignInError::Refused(why)),
            Err(NoTokens::Client) if client_secret.is_some() => {
                Err(SignInError::WrongClientIdOrSecret)
            }
            Err(NoTokens::Client) if slot.needs_app() => Err(SignInError::UnknownClientId),
            Err(NoTokens::Client) => {
                self.forget_client(slot, client_id).await?;
                Err(SignInError::Forgotten)
            }
            Err(NoTokens::Other(e)) => Err(e),
        }
    }

    async fn forget_client(&self, slot: &Slot, client_id: String) -> Result<(), SignInError> {
        let account = slot.id.clone();
        let forgotten = self
            .0
            .db
            .call(move |c| store::forget_client(c, &account, &client_id));
        forgotten.await.map_err(SignInError::Database)
    }

    /// The old tokens are not revoked: for the same account that might end the new ones too.
    async fn signed_in(
        &self,
        slot: &Arc<Slot>,
        app: OwnApp,
        tokens: Tokens,
        deadline: Instant,
    ) -> Result<(), SignInError> {
        let now = self.0.clock.now();
        let new = SignIn {
            number: slot.next_number(),
            client_id: app.client_id.clone(),
            expires_at: tokens.lasts.map(|secs| now.saturating_add(secs)),
            access_token: Some(tokens.access),
            refresh_token: tokens.refresh,
            renewed_at: Some(now),
            problem: None,
            signed_in_as: None,
            identity: None,
            sites: None,
            tools: None,
            listed_at: None,
            list_problem: None,
        };
        let check = self.check_of(&slot.service.id);
        let check = timeout_at(deadline, check.lock_owned()).await;
        let new = match &check {
            Ok(_alone) => self.of_another_person(slot, app, new, deadline).await?,
            Err(_) => new,
        };
        let kept = self.change(slot, move |_, old| {
            let (tools, listed_at) = old
                .map(|old| (old.tools, old.listed_at))
                .unwrap_or_default();
            Ok(Some(SignIn {
                tools,
                listed_at,
                ..new
            }))
        });
        kept.await.map_err(SignInError::Database)?;
        drop(check);
        self.read_again(slot);
        Ok(())
    }

    pub(crate) async fn sign_out(&self, slot: &Arc<Slot>) -> Result<(), String> {
        let leaving = Leaving::new(slot);
        let (services, slot) = (self.clone(), slot.clone());
        let sign_out = async move {
            let _leaving = leaving;
            let _turn = slot.turn.lock().await;
            let old = slot.sign_in();
            let secret = slot.app_secret();
            services.change(&slot, |_, _| Ok(None)).await?;
            if let Some(old) = old {
                let revoke = services.clone();
                let slot = slot.clone();
                let revoke = async move { revoke.revoke(&slot, old, secret).await };
                services.0.runtime.spawn(revoke);
            }
            Ok(())
        };
        let done = self.0.runtime.spawn(sign_out).await;
        done.unwrap_or_else(|e| Err(e.to_string()))
    }

    async fn revoke(&self, slot: &Slot, old: SignIn, client_secret: Option<Secret>) {
        if old.refresh_token.is_none() && old.access_token.is_none() {
            return;
        }
        let deadline = Instant::now() + self.0.limits.revoke;
        if let Ok(metadata) = self.metadata(slot, deadline).await {
            let oauth = self.oauth(slot);
            let secret = client_secret.as_ref();
            oauth.revoke(&metadata, &old, secret, deadline).await;
        }
    }

    pub(crate) async fn metadata(
        &self,
        slot: &Slot,
        deadline: Instant,
    ) -> Result<Metadata, SignInError> {
        if let Some(metadata) = lock(&slot.metadata).clone() {
            return Ok(metadata);
        }
        let metadata = self.oauth(slot).find(deadline).await?;
        *lock(&slot.metadata) = Some(metadata.clone());
        Ok(metadata)
    }
}

#[cfg(test)]
mod tests;
