//! The lock is `hub_base::lock`.

use axum::response::Response;

pub(crate) use hub_base::lock::*;

use crate::server::AppState;

/// The methods of the same name of [`hub_base::auth::AuthState`].
impl AppState {
    pub(crate) fn lock_after_secs(&self) -> i64 {
        self.auth.lock_after_secs()
    }

    pub(crate) async fn record_unlock_failure(
        &self,
        id_hash: &str,
        password: String,
        on_match: OnMatch,
    ) -> Result<(), Response> {
        self.auth
            .record_unlock_failure(id_hash, password, on_match)
            .await
    }

    pub(crate) async fn finish_unlock(&self, id_hash: &str) -> Result<(), Response> {
        self.auth.finish_unlock(id_hash).await
    }

    pub(crate) fn sign_in_gone(&self, id_hash: &str) -> Response {
        self.auth.sign_in_gone(id_hash)
    }
}
