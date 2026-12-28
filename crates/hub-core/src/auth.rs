//! Signing in is `hub_base::auth`; its tests are here, as they need the store.

pub use hub_base::auth::*;

#[cfg(test)]
use axum::http::{HeaderMap, header};

use crate::server::AppState;

impl AppState {
    /// [`AuthState::sign_in_alive`].
    pub(crate) async fn sign_in_alive(&self, id_hash: &str) -> Result<bool, String> {
        self.auth.sign_in_alive(id_hash).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_password_checks_in_order() {
        assert_eq!(
            check_new_password("abcdefgh", "abcdefgi"),
            Err("Passwords don't match.")
        );
        assert_eq!(
            check_new_password("abcdefg", "abcdefg"),
            Err("Password must be at least 8 characters.")
        );
        let long = "a".repeat(1025);
        assert_eq!(
            check_new_password(&long, &long),
            Err("Password must be at most 1024 characters.")
        );
        let max = "a".repeat(1024);
        assert_eq!(check_new_password(&max, &max), Ok(()));
        assert_eq!(check_new_password("abcdefgh", "abcdefgh"), Ok(()));
    }

    #[test]
    fn length_counts_characters_not_bytes() {
        // 8 characters, 24 bytes.
        let pw = "密碼密碼密碼密碼";
        assert_eq!(check_new_password(pw, pw), Ok(()));
        let pw = "密碼密碼密碼密";
        assert!(check_new_password(pw, pw).is_err());
        let long = "密".repeat(1024);
        assert_eq!(check_new_password(&long, &long), Ok(()));
    }

    #[test]
    fn hash_and_verify() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = crate::store::open(dir.path()).unwrap();
        set_password(&mut conn, "correct horse").unwrap();
        let hash: String = conn
            .query_row("SELECT password_hash FROM auth", [], |r| r.get(0))
            .unwrap();
        assert!(hash.starts_with("$argon2id$"), "{hash}");
        assert!(!hash.contains("correct horse"));
        assert!(verify_password(&hash, "correct horse"));
        assert!(!verify_password(&hash, "correct horsf"));
        assert!(!verify_password("not a hash", "correct horse"));
    }

    #[test]
    fn set_password_replaces_and_ends_sign_ins() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = crate::store::open(dir.path()).unwrap();
        set_password(&mut conn, "first password").unwrap();
        conn.execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at) VALUES ('x', 1, 1)",
            [],
        )
        .unwrap();
        set_password(&mut conn, "second password").unwrap();
        let (rows, sessions): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM auth), (SELECT COUNT(*) FROM login_sessions)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((rows, sessions), (1, 0));
    }

    #[test]
    fn cookie_parsing() {
        let mut h = HeaderMap::new();
        h.append(
            header::COOKIE,
            "a=1; alweice_session_7802=no".parse().unwrap(),
        );
        h.append(
            header::COOKIE,
            "alweice_session_7801=yes; b=2".parse().unwrap(),
        );
        assert_eq!(cookie_value(&h, 7801).as_deref(), Some("yes"));
        assert_eq!(cookie_value(&h, 7802).as_deref(), Some("no"));
        assert_eq!(cookie_value(&h, 7803), None);
        let mut empty = HeaderMap::new();
        empty.append(header::COOKIE, "alweice_session_7801=".parse().unwrap());
        assert_eq!(cookie_value(&empty, 7801), None);
    }

    #[test]
    fn bearer_parsing() {
        let mut h = HeaderMap::new();
        assert_eq!(bearer(&h), None);
        h.insert(header::AUTHORIZATION, "Bearer abc".parse().unwrap());
        assert_eq!(bearer(&h), Some("abc"));
        h.insert(header::AUTHORIZATION, "Basic abc".parse().unwrap());
        assert_eq!(bearer(&h), None);
    }

    #[test]
    fn secret_comparison() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abc", "abd"));
        assert!(!same_secret("abc", "abcd"));
    }

    #[test]
    fn hashes_are_sha256_hex() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
