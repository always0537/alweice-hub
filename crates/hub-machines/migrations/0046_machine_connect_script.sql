-- machines.connect_script: the command this computer runs when the machine cannot be reached and
-- something needs it (PRD-83). NULL: none.
ALTER TABLE machines ADD COLUMN connect_script TEXT;
