CREATE TABLE service_accounts (
    id             TEXT PRIMARY KEY NOT NULL,
    service        TEXT NOT NULL,
    name           TEXT NOT NULL,
    about          TEXT NOT NULL,
    starts_on      INTEGER NOT NULL,
    signed_in_once INTEGER NOT NULL,
    place          INTEGER NOT NULL
);
CREATE UNIQUE INDEX service_accounts_name ON service_accounts (service, name COLLATE NOCASE);

INSERT INTO service_accounts (id, service, name, about, starts_on, signed_in_once, place)
SELECT lower(hex(randomblob(16))), service, 'main', '', 1,
       service IN (SELECT service FROM service_sign_ins UNION SELECT service FROM service_tools), 1
FROM (
    SELECT service FROM service_sign_ins
    UNION SELECT service FROM service_clients
    UNION SELECT service FROM service_tools
    UNION SELECT service FROM service_allowed
    UNION SELECT service FROM service_agents
    UNION SELECT service FROM service_projects
    UNION SELECT service FROM service_apps
);

ALTER TABLE service_sign_ins RENAME COLUMN account TO signed_in_as;
ALTER TABLE service_sign_ins ADD COLUMN identity TEXT;
ALTER TABLE service_agents ADD COLUMN is_on INTEGER NOT NULL DEFAULT 0;

ALTER TABLE service_sign_ins RENAME COLUMN service TO account_id;
ALTER TABLE service_clients RENAME COLUMN service TO account_id;
ALTER TABLE service_tools RENAME COLUMN service TO account_id;
ALTER TABLE service_allowed RENAME COLUMN service TO account_id;
ALTER TABLE service_agents RENAME COLUMN service TO account_id;
ALTER TABLE service_projects RENAME COLUMN service TO account_id;
ALTER TABLE service_apps RENAME COLUMN service TO account_id;

UPDATE service_sign_ins SET account_id = (SELECT id FROM service_accounts WHERE service = account_id);
UPDATE service_clients SET account_id = (SELECT id FROM service_accounts WHERE service = account_id);
UPDATE service_tools SET account_id = (SELECT id FROM service_accounts WHERE service = account_id);
UPDATE service_allowed SET account_id = (SELECT id FROM service_accounts WHERE service = account_id);
UPDATE service_agents SET account_id = (SELECT id FROM service_accounts WHERE service = account_id);
UPDATE service_projects SET account_id = (SELECT id FROM service_accounts WHERE service = account_id);
UPDATE service_apps SET account_id = (SELECT id FROM service_accounts WHERE service = account_id);
