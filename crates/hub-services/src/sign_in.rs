//! Signing in to a service: the user's browser goes to the service's page and comes back with a
//! code.

use std::sync::Arc;

use hub_base::auth::same_secret;
use hub_base::random_secret;
use tokio::time::{Instant, timeout};

use crate::errors::{Reason, SignInError, said};
use crate::oauth::{Metadata, NoTokens, OAuth, Tokens, sign_in_page};
use crate::secret::Secret;
use crate::services::{Leaving, Services, Slot, lock};
use crate::store::{self, SignIn};

/// Where the service sends the browser back to, after the Hub's own address: a page of the web app,
/// as the sign-in cookie does not come along with a visit from another site.
const CALLBACK_PAGE: &str = "/services/callback";

/// How many seconds the user has at the service.
const PENDING_SECS: i64 = 15 * 60;

/// The presses of the button that signs in to one service.
#[derive(Default)]
pub(crate) struct Attempt {
    presses: u64,
    /// What the last press waits for.
    pub(crate) pending: Option<Pending>,
}

/// A browser is at the service's page. Only in memory: a Hub that starts again knows none.
#[derive(Debug)]
pub(crate) struct Pending {
    pub(crate) state: Secret,
    pub(crate) verifier: Secret,
    pub(crate) redirect_uri: String,
    pub(crate) client_id: String,
    pub(crate) metadata: Metadata,
    /// The browser that pressed: no other may finish it.
    pub(crate) id_hash: String,
    /// Unix seconds.
    pub(crate) since: i64,
}

/// What the browser came back with.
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

    /// The address of the service's sign-in page for the browser `id_hash`, which has the Hub open
    /// at `origin`. Whatever an earlier press waits for is over.
    pub(crate) async fn connect(
        &self,
        slot: &Slot,
        origin: &str,
        id_hash: String,
    ) -> Result<String, SignInError> {
        let (press, unreturned) = {
            let mut attempt = lock(&slot.attempt);
            attempt.presses += 1;
            (attempt.presses, attempt.pending.take())
        };
        let redirect_uri = format!("{origin}{CALLBACK_PAGE}");
        // A service that forgot the Hub says so on its own page and does not send the browser back.
        // Before anything that may fail: the next press would not know of that one.
        if let Some(last) = unreturned.filter(|last| last.redirect_uri == redirect_uri)
            && slot.service.client_id.is_none()
        {
            self.forget_client(slot, last.client_id).await?;
        }
        let deadline = Instant::now() + self.0.limits.sign_in;
        let metadata = self.oauth(slot).find(deadline).await?;
        *lock(&slot.metadata) = Some(metadata.clone());
        let client_id = match &slot.service.client_id {
            Some(id) => id.clone(),
            None => {
                self.registered(slot, &metadata, &redirect_uri, deadline)
                    .await?
            }
        };
        let (state, verifier) = (random_secret(), random_secret());
        let scopes = &slot.service.scopes;
        let url = sign_in_page(
            &metadata,
            scopes,
            &client_id,
            &redirect_uri,
            &state,
            &verifier,
        );
        let mut attempt = lock(&slot.attempt);
        // Another press may have come while the service was asked.
        if attempt.presses == press {
            attempt.pending = Some(Pending {
                state: Secret(state),
                verifier: Secret(verifier),
                redirect_uri,
                client_id,
                metadata,
                id_hash,
                since: self.0.clock.now(),
            });
        }
        Ok(url)
    }

    /// What the Hub is called at the service, which it registers itself with once for each address
    /// until it is forgotten there.
    async fn registered(
        &self,
        slot: &Slot,
        metadata: &Metadata,
        redirect_uri: &str,
        deadline: Instant,
    ) -> Result<String, SignInError> {
        let key = (slot.service.id.clone(), redirect_uri.to_string());
        let known = self.0.db.call(move |c| store::client(c, &key.0, &key.1));
        if let Some(id) = known.await.map_err(SignInError::Database)? {
            return Ok(id);
        }
        let oauth = self.oauth(slot);
        let id = oauth.register(metadata, redirect_uri, deadline).await?;
        let row = (
            slot.service.id.clone(),
            redirect_uri.to_string(),
            id.clone(),
        );
        let saved = self
            .0
            .db
            .call(move |c| store::save_client(c, &row.0, &row.1, &row.2));
        saved.await.map_err(SignInError::Database)?;
        Ok(id)
    }

    /// Takes the sign-in that waits for `state` in the browser `id_hash`: it is used up.
    pub(crate) fn returned(&self, state: &str, id_hash: &str) -> Option<(Arc<Slot>, Pending)> {
        let now = self.0.clock.now();
        self.0.slots.iter().find_map(|slot| {
            let mut attempt = lock(&slot.attempt);
            let pending = attempt.pending.take_if(|pending| {
                same_secret(&pending.state.0, state) && pending.id_hash == id_hash
            })?;
            (now - pending.since < PENDING_SECS).then(|| (slot.clone(), pending))
        })
    }

    /// Ends a sign-in the browser came back from. When this is dropped or takes too long, it goes on
    /// by itself.
    pub(crate) async fn finish(
        &self,
        slot: &Arc<Slot>,
        pending: Pending,
        returned: Returned,
    ) -> Result<(), SignInError> {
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
        let _exchange = self
            .exchange_starts()
            .ok_or(SignInError::Unreachable(Reason::Failed))?;
        let deadline = Instant::now() + self.0.limits.sign_in;
        let Pending {
            client_id,
            metadata,
            ..
        } = pending;
        let fields = [
            ("grant_type", "authorization_code"),
            ("code", &code.0),
            ("redirect_uri", &pending.redirect_uri),
            ("client_id", &client_id),
            ("code_verifier", &pending.verifier.0),
            ("resource", &metadata.resource),
        ];
        let oauth = self.oauth(slot);
        match oauth.tokens("sign in", &metadata, &fields, deadline).await {
            Ok(tokens) => self.signed_in(slot, client_id, tokens).await,
            Err(NoTokens::Grant(why)) => Err(SignInError::Refused(why)),
            Err(NoTokens::Client) if slot.service.client_id.is_some() => {
                Err(SignInError::Unsupported)
            }
            Err(NoTokens::Client) => {
                self.forget_client(slot, client_id).await?;
                Err(SignInError::Forgotten)
            }
            Err(NoTokens::Other(e)) => Err(e),
        }
    }

    /// The next press of the button registers the Hub again.
    async fn forget_client(&self, slot: &Slot, client_id: String) -> Result<(), SignInError> {
        let service = slot.service.id.clone();
        let forgotten = self
            .0
            .db
            .call(move |c| store::forget_client(c, &service, &client_id));
        forgotten.await.map_err(SignInError::Database)
    }

    /// Keeps a new sign-in. It may be another account's: what was read with the old one goes, but
    /// for the list of tools, which stays until there is a new one, as sessions use it. The old
    /// tokens are not revoked: for the same account that might end the new ones too.
    async fn signed_in(
        &self,
        slot: &Arc<Slot>,
        client_id: String,
        tokens: Tokens,
    ) -> Result<(), SignInError> {
        let number = slot.next_number();
        let now = self.0.clock.now();
        let kept = self.change(slot, move |_, old| {
            let (tools, listed_at) = old
                .map(|old| (old.tools, old.listed_at))
                .unwrap_or_default();
            Ok(Some(SignIn {
                number,
                client_id,
                expires_at: tokens.lasts.map(|secs| now.saturating_add(secs)),
                access_token: Some(tokens.access),
                refresh_token: tokens.refresh,
                renewed_at: Some(now),
                problem: None,
                account: None,
                sites: None,
                tools,
                listed_at,
                list_problem: None,
            }))
        });
        kept.await.map_err(SignInError::Database)?;
        self.read_again(slot);
        Ok(())
    }

    /// Signs out of a service. Goes on when this is dropped: the user wanted it.
    pub(crate) async fn sign_out(&self, slot: &Arc<Slot>) -> Result<(), String> {
        let leaving = Leaving::new(slot);
        let (services, slot) = (self.clone(), slot.clone());
        let sign_out = async move {
            let _leaving = leaving;
            let _turn = slot.turn.lock().await;
            let old = slot.sign_in();
            services.change(&slot, |_, _| Ok(None)).await?;
            if let Some(old) = old {
                let revoke = services.clone();
                let slot = slot.clone();
                let revoke = async move { revoke.revoke(&slot, old).await };
                services.0.runtime.spawn(revoke);
            }
            Ok(())
        };
        let done = self.0.runtime.spawn(sign_out).await;
        done.unwrap_or_else(|e| Err(e.to_string()))
    }

    /// Tells the service that a sign-in is over, as far as that works.
    async fn revoke(&self, slot: &Slot, old: SignIn) {
        let Some(token) = old.refresh_token.or(old.access_token) else {
            return;
        };
        let deadline = Instant::now() + self.0.limits.revoke;
        if let Ok(metadata) = self.metadata(slot, deadline).await {
            let oauth = self.oauth(slot);
            oauth
                .revoke(&metadata, &old.client_id, &token, deadline)
                .await;
        }
    }

    /// What the service says of signing in, asked once in each run of the Hub.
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
