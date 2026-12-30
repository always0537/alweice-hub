CREATE TABLE workers (
    session      TEXT PRIMARY KEY,
    lead         TEXT NOT NULL,
    lead_hub     TEXT NOT NULL,
    lead_title   TEXT NOT NULL,
    lead_machine TEXT NOT NULL,
    no           INTEGER NOT NULL DEFAULT 0,
    read         INTEGER NOT NULL DEFAULT 0,
    state        TEXT,
    reason       TEXT,
    background   INTEGER NOT NULL DEFAULT 0,
    user_said    TEXT NOT NULL DEFAULT '[]',
    running      INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE teams (
    lead TEXT PRIMARY KEY,
    hub  TEXT NOT NULL,
    held INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE team_elsewhere (
    lead    TEXT NOT NULL,
    worker  TEXT NOT NULL,
    hub     TEXT NOT NULL,
    title   TEXT NOT NULL,
    machine TEXT NOT NULL,
    PRIMARY KEY (lead, worker)
);

CREATE TABLE team_mail (
    seq     INTEGER PRIMARY KEY,
    id      TEXT NOT NULL UNIQUE,
    session TEXT NOT NULL,
    sender  TEXT NOT NULL,
    mail    TEXT NOT NULL
);
CREATE INDEX team_mail_session ON team_mail (session, seq);
