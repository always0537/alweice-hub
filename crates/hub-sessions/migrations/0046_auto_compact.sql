CREATE TABLE auto_compact_default (
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    threshold INTEGER NOT NULL CHECK (threshold BETWEEN 0 AND 99)
);

ALTER TABLE sessions ADD COLUMN auto_compact INTEGER CHECK (auto_compact BETWEEN 0 AND 99);
