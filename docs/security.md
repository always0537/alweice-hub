# Security

The core (`alweice-hub serve`) runs as the user who started it and can do whatever that user can.
This page lists every way in and what guards it, then the risks that are accepted on purpose.

## Ways in and their guards

| Way in | Guard | Where |
| :--- | :--- | :--- |
| The HTTP port | Listens on `127.0.0.1` only, so other machines cannot connect directly; they can only come in through a reverse proxy the user runs on this machine (such as `tailscale serve`). `Host` must be `127.0.0.1:<port>`, `localhost:<port>` or the name and port of an origin listed in `proxy-origins`, exactly equal (otherwise `421`), which stops a site that points its own name at 127.0.0.1 (DNS rebinding). Bodies are limited to 64 KiB (`413`). | `hub-core/src/guard.rs`, `server.rs` |
| No password set yet | Every `/api/*` request except `GET /api/auth/state` and `POST /api/auth/login` gets `403 NO_PASSWORD`, with or without the CLI token. Login itself answers `NO_PASSWORD` too. The password can only be set by `alweice-hub password set` in a terminal, so nobody can claim the web app before its owner. | `hub-core/src/auth.rs` |
| Sign-in | The browser holds a random 32-byte ID in the cookie `alweice_session_<port>`; the core keeps only its SHA-256, so the database does not hold usable sign-ins. A sign-in ends after 30 days without use, on sign-out, after 5 wrong passwords in a row on the lock screen, and when the password is set again. Every cookie request reads the database, so these take effect on the next request. Each sign-in is also a device with a random device id (not derived from the cookie), a name taken from the browser's User-Agent and the time it was last used. The CLI sends `Authorization: Bearer <token>`. | `hub-core/src/auth.rs` |
| Locked devices | A browser locks after 5 minutes without use, when you lock it, or when it goes to the background on a phone. Whether a device is locked lives only in the core's memory, so every device is locked after the core starts. While locked, its cookie gets `423 LOCKED` on every `/api/*` request except `GET /api/auth/state`, `POST /api/auth/login`, `POST /api/auth/logout`, `POST /api/lock`, `POST /api/unlock` and the two passkey unlock routes, `POST /api/unlock/passkey/options` and `POST /api/unlock/passkey`; this is decided in the core, so a copied cookie used from `curl` is refused the same way. Use is reported by the browser (`POST /api/activity`), and only the time the core receives it counts; a locked device cannot report use. Unlocking checks the Hub password with Argon2, even when the device is not locked; each device's wrong passwords are counted in the database before the password is compared (so they survive a restart, and attempts sent together are all counted), and the 5th in a row signs that device out. This count is separate from the sign-in page's. The CLI's token and the agents' `/mcp` endpoint are never locked. A device's event socket is closed with `4423` as soon as it locks, and a locked device cannot open one (`423`). | `hub-core/src/lock.rs`, `auth.rs`, `events.rs` |
| Passkeys (fingerprint unlock) | A browser can register one passkey for its device and unlock with it. The core checks the WebAuthn answers itself: only ES256 and RS256 keys are accepted, and attestation is not checked (`attestation: none`), so no authenticator maker is required or trusted. The origin and rpId are those of the address the request came to: `http://localhost:<port>`, or an `https://` origin in `proxy-origins`, each with a passkey of its own; `127.0.0.1`, `http://` proxy addresses and proxies at an IP address cannot use passkeys (`409 PASSKEY_UNAVAILABLE`). Every registration and unlock needs a new challenge from the core: 32 random bytes kept in memory for that sign-in, valid for 2 minutes and once. The authenticator must report both user presence and user verification (a fingerprint, or the device's PIN or password), the signature is over the authenticator data and the hash of the client data, and a sign count must go up when both sides have one. The passkey's user handle is the device's `device_id` (16 random bytes, nothing about the account). Registering needs the Hub password again unless the sign-in is less than a minute old; a password that is given is always checked, and wrong ones count toward the same 5 per device as the lock screen. Failed passkey unlocks are not counted: the device limits its own attempts. The passkey (credential id, COSE key, algorithm, sign count) is kept on the device's sign-in row and goes with it: after signing out, being removed, or setting the password again, the Hub no longer accepts it, though the authenticator still holds it. Only a signed-in browser may use these routes; the CLI's token gets `403 BROWSER_ONLY`. | `hub-core/src/webauthn.rs`, `passkey.rs` |
| Device list (`/api/devices`) | Only a signed-in browser may use it (the CLI's token gets `403 BROWSER_ONLY`), and a locked one cannot (`423`). Any unlocked device sees every signed-in device (its name, whether it is in use or locked, when it was last used and whether it has a fingerprint) and can remove any of them, itself included. The list never shows a cookie, its hash or a passkey's key. A removed device's sign-in is deleted first, so its next request gets `401`; then its live updates are cut at once (its event socket closes with `4401`); its fingerprint goes with the sign-in. A device is named by a random device id that has nothing to do with its sign-in cookie, so knowing it gives no way in. Removing another device needs no password: the most it can do is make the owner sign in again on that device, and it reads nothing from it. | `hub-core/src/devices.rs` |
| Guessing the password | Sign-ins run one at a time. After 5 wrong passwords in a row, every sign-in is refused for 60 seconds without checking the password (`429`). | `hub-core/src/auth.rs` |
| Pages on other web sites | The cookie is `SameSite=Strict` and `HttpOnly`. Non-GET `/api/*` requests that carry an `Origin` other than the core's own or one listed in `proxy-origins` (scheme, name and port exactly equal) get `403 CROSS_SITE`. `proxy-origins` can only be set with `alweice-hub config` in a terminal on this machine; the web app can neither see nor change it. Every non-GET `/api/*` request must be `Content-Type: application/json` (`415` otherwise), which a page can only send after a CORS preflight; `OPTIONS` always gets `405` and no response carries CORS headers, so the preflight fails. `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'` keeps the web app out of other sites' frames. WebSocket upgrades use the same `Origin` check (`guard::check_origin`). | `hub-core/src/guard.rs` |
| The token file and the data folder | The `token` file is written to a temporary file whose permissions are set before anything is written, then renamed into place: mode `0600` on Linux; on Windows an ACL without inheritance granting only the current user, SYSTEM and Administrators. On Linux the data folder is `0700`; on Windows it keeps the ACL of the user's profile folder, which other users cannot read. A new token is written every time the core starts. | `hub-platform` |
| The password | Stored as an Argon2id hash. `password set` does not echo it, and it is never written to the log, the terminal or any file. Length 8 to 1024 characters. | `hub-cli/src/password.rs`, `hub-core/src/auth.rs` |
| Web files | The request path is decoded and normalized; `..`, `\`, `:` and NUL segments get `404`, and the resolved file must lie inside the web folder (symbolic links included). | `hub-core/src/web.rs` |
| Sessions | `/api/sessions*` and `/api/agents/{id}/existing-sessions` sit behind the same checks and sign-in as every other route; so does everything done in a chat: starting a session, sending a message, stopping a turn, stopping one piece of background work, answering the agent, switching its model or mode, ending, resuming, and removing a session that is running (which ends it first). A working folder is only normalized, compared and passed to the agent as data, never run; a session id must be a UUID before it names a file or reaches an agent. What you type and your answers only go to the agent's input, never into a command line, and an answer must be one of the options the agent offered. A background task id is only passed on to the agent when it is in the session's current list and can be stopped. Removing a session or an agent never touches the agent's own history. | `hub-core/src/sessions_api.rs`, `hub-core/src/sessions/` |
| Folder listing (`GET /api/dirs`) | Behind the same checks and sign-in as every other route. It lists only the names of a folder's subfolders (at most 2000), never files or what is in them, so the web app can offer a folder picker; whoever is signed in can see folder names anywhere this user can read, which is less than they can already do by asking an agent. The path is normalized like every folder a user types and only passed to the file system's directory listing. | `hub-core/src/dirs.rs` |
| Live updates (`/api/events`) | A WebSocket that only sends: what a client sends on it is ignored. Before it opens, it passes the same checks and sign-in as every other route, including the `Origin` check, so a page on another site cannot open it. When you sign out or a device locks (also when its 5 minutes without use run out), its open windows lose their live updates at once: a locked device's socket is closed with `4423`. Every 20 seconds the core also checks the browser's sign-in again, so after the password is set again or a sign-in expires, open windows lose their live updates within 20 seconds. | `hub-core/src/events.rs`, `hub-core/src/guard.rs` |
| Updates (`alweice-hub update`) | Only a `SHA256SUMS` whose Ed25519 signature checks out with the public key built into the installed version is trusted. What is signed is `alweice-hub release v<version>\n` followed by `SHA256SUMS`, so the files of an older release cannot pass for a newer version number. Every downloaded file must then match its SHA-256 in it. Nothing downloaded runs until all of that passes; until then it stays in `<data folder>/update/`. Downloads go over HTTPS only, and in a release build the download address and the public key are compile-time constants: no environment variable or setting changes them. | `hub-client/src/release.rs`, `hub-cli/src/update.rs` |
| The latest version (`latest.json` on GitHub Pages) | It only decides which version to fetch. A version number in the wrong format is an error; a version not newer than the installed one is not downloaded (no downgrades); files of another version than the one it names fail the signature check. | `hub-client/src/release.rs`, `hub-cli/src/update.rs` |
| The signing key | The private key is only in the secret `UPDATE_SIGNING_KEY` of the GitHub environment `release`. Only the signing step of the `publish` job, which runs for a pushed `v*` tag, gets it: that step only runs the xtask built in an earlier step without the secret, and no third-party action; pull request jobs never get it. Right after signing, the signature is checked with the built-in public key, and the release is not published when that fails. | `.github/workflows/release.yml`, `xtask/src/release/` |

The log (`logs/core.log`) records start, stop and internal errors; it never holds a password,
token or cookie value. It is rotated daily: an earlier day's log becomes `logs/core-<date>.log`,
and dated logs older than 30 days are deleted.

## Accepted risks

- **Pages served from other ports on this machine count as the same site.** Browsers do not
  separate cookies by port, and `SameSite` compares sites, not ports: a page on
  `http://127.0.0.1:3000` sends the core's cookie along. Such a page cannot change anything,
  because its non-GET requests carry `Origin: http://127.0.0.1:3000` and get `403 CROSS_SITE`,
  and JSON requests from it need a preflight that fails.
- **The sign-in lock is shared by everyone.** The count of wrong passwords is not per browser.
  Another user on this machine can reach `127.0.0.1` too, and so can everyone a reverse proxy
  listed in `proxy-origins` lets in: to the core, requests through the proxy look the same as
  requests from this machine. By sending wrong passwords, any of them can keep everyone, the
  owner included, from signing in to the web app, 60 seconds at a time. What keeps people out
  is the password and the proxy's own access control. The CLI is not affected (it uses the
  token).
- **Knowing the password or the device's PIN is enough.** Unlocking only checks that whoever is at
  the device knows the Hub password, or can unlock its passkey (a fingerprint, or the device's
  PIN or password). Someone who knows them is taken for you.
- **The browser may have saved the password.** If the browser fills the password in on the lock
  screen, anyone at the device can unlock it. The lock is only as strong as what the browser
  keeps.
- **A draft can be seen while locked.** Text typed but not sent stays in the page while it is
  locked; the developer tools show it, even though the lock screen covers it.
- **Phones show a picture of the page among recent apps.** The lock comes when the page goes to
  the background, but the phone may already have taken that picture.
- **A locked sign-in still counts as used.** Requests from a locked device (such as reading
  `auth/state`) still move its 30-day expiry, so a device left locked does not sign itself out.
- **A picture opened in another tab stays on screen.** It is a separate page; it keeps showing
  after the device locks, until it is loaded again, which is refused while locked.
- **Using a picture's frame is not use.** What you do inside a picture's frame does not keep the
  device unlocked: the page there is written by an agent and could report use by itself, which
  would keep the device from ever locking.
- **Another user can take the port while the core is not running.** Any user on this machine can
  listen on `127.0.0.1:<port>`. The CLI would then send that program the token, so the token is
  replaced every time the core starts: a token caught this way is useless once the real core
  starts. A browser would send that program its cookie, and a fake sign-in page could collect
  the password typed into it; nothing on a single machine can tell the real core from an
  impostor on the same port.
- **The install scripts check SHA-256 only.** The scripts and the files come from the same
  Release; if the whole Release is replaced, a first install or running the install command
  again does not notice. Only `update` checks the signature.
- **No key rotation.** If the private key is lost or leaked, a release with a new public key
  comes out. The older versions' `update` refuses it and says to run the install command again;
  that one time, only SHA-256 protects the download.
- **A new release can be hidden.** Someone who can change GitHub Pages or intercept the
  connection can make `latest.json` name the installed or an older version, and `update` then finds
  nothing to do. They cannot get an older version or an unsigned file installed, but the
  new version stays out of sight.
- **Checking for new versions contacts GitHub Pages.** The core connects to
  `always0537.github.io` after it starts and every 6 hours. To keep it from connecting, run
  `alweice-hub config set update-check off`.
