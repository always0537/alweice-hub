-- machines.trusted_build: the SHA-256 of the remote Hub's program the user chose to connect to
-- though it is no official release, or `unknown` for one that could not be read (PRD-59). NULL
-- until they chose one.
ALTER TABLE machines ADD COLUMN trusted_build TEXT;
