-- Web Push (PRD-25): the browsers that asked for notifications, and the Hub's own VAPID key.
-- `push/mod.rs` writes both. No foreign keys (no other table has them): a subscription whose
-- sign-in is gone is deleted the next time the core lists the live ones.
--
-- push_subscriptions: one row per browser subscription, at most one per sign-in.
--   endpoint: the push service URL the browser gave; where the core POSTs.
--   p256dh:   the browser's public key, an uncompressed P-256 point (65 bytes).
--   auth:     the browser's authentication secret (16 bytes).
--   id_hash:  the sign-in it belongs to (`login_sessions.id_hash`).
--   gone:     1 once the push service answered 404 or 410; never sent to again, and keeps the
--             same endpoint from being saved back.
CREATE TABLE push_subscriptions (
    endpoint TEXT PRIMARY KEY,
    p256dh   BLOB NOT NULL,
    auth     BLOB NOT NULL,
    id_hash  TEXT NOT NULL,
    gone     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX push_subscriptions_id_hash ON push_subscriptions (id_hash);

-- push_vapid: the Hub's VAPID key, made the first time it is needed and never changed (a new one
-- would end every subscription). At most one row.
--   pkcs8: the ECDSA P-256 private key as PKCS#8; the public key comes from it.
CREATE TABLE push_vapid (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    pkcs8 BLOB NOT NULL
);
