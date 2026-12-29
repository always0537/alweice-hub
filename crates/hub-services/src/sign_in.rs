//! Signing in to a service: the user's browser goes to the service's page and comes back with a
//! code.

use hub_base::random_secret;
use tokio::time::Instant;

use crate::errors::SignInError;
use crate::oauth::{Metadata, OAuth, sign_in_page};
use crate::secret::Secret;
use crate::services::{Services, Slot, lock};

/// Where the service sends the browser back to, after the Hub's own address: a page of the web app,
/// as the sign-in cookie does not come along with a visit from another site.
const CALLBACK_PAGE: &str = "/services/callback";

/// The presses of the button that signs in to one service.
#[derive(Default)]
pub(crate) struct Attempt {
    presses: u64,
    /// What the last press waits for.
    pub(crate) pending: Option<Pending>,
}

/// A browser is at the service's page. Only in memory: a Hub that starts again knows none.
#[derive(Debug)]
#[expect(dead_code, reason = "the next commit finishes a sign-in")]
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
        let press = {
            let mut attempt = lock(&slot.attempt);
            attempt.pending = None;
            attempt.presses += 1;
            attempt.presses
        };
        let deadline = Instant::now() + self.0.limits.sign_in;
        let metadata = self.oauth(slot).find(deadline).await?;
        let redirect_uri = format!("{origin}{CALLBACK_PAGE}");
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

    /// What the Hub is called at the service, which it registers itself with once for each address.
    async fn registered(
        &self,
        slot: &Slot,
        metadata: &Metadata,
        redirect_uri: &str,
        deadline: Instant,
    ) -> Result<String, SignInError> {
        let key = (slot.service.id.clone(), redirect_uri.to_string());
        let known = self
            .0
            .db
            .call(move |c| crate::store::client(c, &key.0, &key.1));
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
            .call(move |c| crate::store::save_client(c, &row.0, &row.1, &row.2));
        saved.await.map_err(SignInError::Database)?;
        Ok(id)
    }
}
