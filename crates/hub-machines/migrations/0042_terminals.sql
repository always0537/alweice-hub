ALTER TABLE started ADD COLUMN kind TEXT NOT NULL DEFAULT 'session';
ALTER TABLE machines ADD COLUMN terminals_cache TEXT;
