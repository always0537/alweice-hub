-- The outside services the user signs in to, whose tools the Hub gives its agents (PRD-72).
--
-- service_clients: what the Hub is called at a service it registered itself with. A row goes when the
-- service seems to have forgotten the Hub, and the next sign-in registers again: it answers a request
-- for tokens with `invalid_client`, or the browser did not come back from its sign-in page.
--   service:      the service's id.
--   redirect_uri: the address the service sends the browser back to; each registers once.
--   client_id:    the name the service gave.
CREATE TABLE service_clients (
    service      TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    client_id    TEXT NOT NULL,
    PRIMARY KEY (service, redirect_uri)
);

-- service_sign_ins: the sign-in to each service, and what was read with it. One without an
-- access_token no longer works: the user has to sign in again.
--   service:       the service's id.
--   client_id:     what the Hub is called in this sign-in.
--   access_token:  what the requests carry.
--   expires_at:    unix seconds when the access token ends; NULL when the service did not say.
--   refresh_token: what gets the next access token; NULL when the service gave none.
--   renewed_at:    unix seconds when the tokens came.
--   problem:       why the sign-in no longer works, as the user is told; NULL while it does.
--   account:       whose sign-in it is, as the service shows them.
--   sites:         the addresses the sign-in reaches, a JSON array.
--   tools:         the last list of tools, a JSON array as the service gave it.
--   listed_at:     unix seconds when that list was read.
--   list_problem:  why the list could not be read since, as the user is told.
CREATE TABLE service_sign_ins (
    service       TEXT PRIMARY KEY NOT NULL,
    client_id     TEXT NOT NULL,
    access_token  TEXT,
    expires_at    INTEGER,
    refresh_token TEXT,
    renewed_at    INTEGER,
    problem       TEXT,
    account       TEXT,
    sites         TEXT,
    tools         TEXT,
    listed_at     INTEGER,
    list_problem  TEXT
);

-- service_tools: the tools the user does not simply allow; one without a row is allowed.
--   service: the service's id.
--   tool:    the tool's name at the service.
--   setting: 'off' or 'ask'.
CREATE TABLE service_tools (
    service TEXT NOT NULL,
    tool    TEXT NOT NULL,
    setting TEXT NOT NULL,
    PRIMARY KEY (service, tool)
);

-- service_allowed: the tools the user allowed for a whole session when asked.
--   machine: the id of the machine the session runs on.
--   session: the session's id there.
--   service: the service's id.
--   tool:    the tool's name at the service.
CREATE TABLE service_allowed (
    machine TEXT NOT NULL,
    session TEXT NOT NULL,
    service TEXT NOT NULL,
    tool    TEXT NOT NULL,
    PRIMARY KEY (machine, session, service, tool)
);
