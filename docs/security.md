# Security

The core (`alweice-hub serve`) runs as the user who started it and can do whatever that user can.
This page lists every way in and what guards it, then the risks that are accepted on purpose.

## Ways in and their guards

| Way in | Guard | Where |
| :--- | :--- | :--- |
| The HTTP port | Listens on `127.0.0.1` only, so other machines cannot connect. `Host` must be `127.0.0.1:<port>` or `localhost:<port>` (otherwise `421`), which stops a site that points its own name at 127.0.0.1 (DNS rebinding). Bodies are limited to 64 KiB (`413`). | `hub-core/src/guard.rs`, `server.rs` |
| No password set yet | Every `/api/*` request except `GET /api/auth/state` and `POST /api/auth/login` gets `403 NO_PASSWORD`, with or without the CLI token. Login itself answers `NO_PASSWORD` too. The password can only be set by `alweice-hub password set` in a terminal, so nobody can claim the web app before its owner. | `hub-core/src/auth.rs` |
| Sign-in | The browser holds a random 32-byte ID in the cookie `alweice_session_<port>`; the core keeps only its SHA-256, so the database does not hold usable sign-ins. A sign-in ends after 30 days without use, on sign-out, and when the password is set again. Every cookie request reads the database, so these take effect on the next request. The CLI sends `Authorization: Bearer <token>`. | `hub-core/src/auth.rs` |
| Guessing the password | Sign-ins run one at a time. After 5 wrong passwords in a row, every sign-in is refused for 60 seconds without checking the password (`429`). | `hub-core/src/auth.rs` |
| Pages on other web sites | The cookie is `SameSite=Strict` and `HttpOnly`. Non-GET `/api/*` requests that carry an `Origin` other than the core's own get `403 CROSS_SITE`. Every non-GET `/api/*` request must be `Content-Type: application/json` (`415` otherwise), which a page can only send after a CORS preflight; `OPTIONS` always gets `405` and no response carries CORS headers, so the preflight fails. `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'` keeps the web app out of other sites' frames. WebSocket upgrades use the same `Origin` check (`guard::check_origin`). | `hub-core/src/guard.rs` |
| The token file and the data folder | The `token` file is written to a temporary file whose permissions are set before anything is written, then renamed into place: mode `0600` on Linux; on Windows an ACL without inheritance granting only the current user, SYSTEM and Administrators. On Linux the data folder is `0700`; on Windows it keeps the ACL of the user's profile folder, which other users cannot read. A new token is written every time the core starts. | `hub-platform` |
| The password | Stored as an Argon2id hash. `password set` does not echo it, and it is never written to the log, the terminal or any file. Length 8 to 1024 characters. | `hub-cli/src/password.rs`, `hub-core/src/auth.rs` |
| Web files | The request path is decoded and normalized; `..`, `\`, `:` and NUL segments get `404`, and the resolved file must lie inside the web folder (symbolic links included). | `hub-core/src/web.rs` |

The log (`logs/core.log`) records start, stop and internal errors; it never holds a password,
token or cookie value.

## Accepted risks

- **Pages served from other ports on this machine count as the same site.** Browsers do not
  separate cookies by port, and `SameSite` compares sites, not ports: a page on
  `http://127.0.0.1:3000` sends the core's cookie along. Such a page cannot change anything,
  because its non-GET requests carry `Origin: http://127.0.0.1:3000` and get `403 CROSS_SITE`,
  and JSON requests from it need a preflight that fails.
- **The sign-in lock is shared by everyone.** The count of wrong passwords is not per browser.
  Another user on this machine can reach `127.0.0.1` too, and by sending wrong passwords can keep
  the owner from signing in to the web app, one minute at a time. The CLI is not affected (it
  uses the token).
- **Another user can take the port while the core is not running.** Any user on this machine can
  listen on `127.0.0.1:<port>`. The CLI would then send that program the token, so the token is
  replaced every time the core starts: a token caught this way is useless once the real core
  starts. A browser would send that program its cookie, and a fake sign-in page could collect
  the password typed into it; nothing on a single machine can tell the real core from an
  impostor on the same port.
