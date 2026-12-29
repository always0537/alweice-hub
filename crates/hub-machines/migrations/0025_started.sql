-- started: the sessions this Hub started or took over on its remote machines (PRD-57). They go on
-- while this Hub is not running, so what lets it talk to them is kept here.
--   machine_id: the machine's id.
--   session_id: the session's id on that machine's Hub.
--   launch:     the secret that Hub gave for it; shown with every request about the session.
CREATE TABLE started (
    machine_id TEXT NOT NULL REFERENCES machines (id) ON DELETE CASCADE,
    session_id TEXT NOT NULL,
    launch     TEXT NOT NULL,
    PRIMARY KEY (machine_id, session_id)
);
