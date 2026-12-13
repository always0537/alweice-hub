-- Each browser sign-in is a device (PRD-27): it gets an id and a name to show in the device list,
-- a count of wrong passwords on the lock screen, and later a passkey for the lock screen.
-- `auth.rs` writes the row on sign-in; `lock.rs` counts the wrong passwords.
--   device_id:       32 lowercase hexadecimal characters (16 random bytes), unrelated to the
--                    cookie and `id_hash`. Rows from before get a random one here. Never NULL
--                    once written (ADD COLUMN cannot add NOT NULL without a constant default).
--   name:            the device's name, from the User-Agent at sign-in; NULL for rows from
--                    before, filled in by the next request with the cookie.
--   created_at:      unix seconds of the sign-in; 0 for rows from before.
--   last_used_at:    unix seconds the device was last used (written at most once a minute);
--                    NULL until it is.
--   unlock_failures: wrong passwords in a row on the lock screen; at 5 the sign-in ends.
--   passkey_id:      the passkey's credential id; NULL when the device has none.
--   passkey_key:     the passkey's public key, the COSE key as received.
--   passkey_alg:     the passkey's COSE algorithm.
--   passkey_count:   the passkey's signature counter.
ALTER TABLE login_sessions ADD COLUMN device_id TEXT;
UPDATE login_sessions SET device_id = lower(hex(randomblob(16)));
CREATE UNIQUE INDEX login_sessions_device_id ON login_sessions (device_id);
ALTER TABLE login_sessions ADD COLUMN name TEXT NULL;
ALTER TABLE login_sessions ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE login_sessions ADD COLUMN last_used_at INTEGER NULL;
ALTER TABLE login_sessions ADD COLUMN unlock_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE login_sessions ADD COLUMN passkey_id BLOB NULL;
ALTER TABLE login_sessions ADD COLUMN passkey_key BLOB NULL;
ALTER TABLE login_sessions ADD COLUMN passkey_alg INTEGER NULL;
ALTER TABLE login_sessions ADD COLUMN passkey_count INTEGER NULL;
