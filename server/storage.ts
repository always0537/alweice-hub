// The Hub writes only here, never into an agent's config folder.
import { existsSync, mkdirSync, readFileSync, renameSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

export const HUB_DIR = join(homedir(), '.alweice-agent-hub');
mkdirSync(HUB_DIR, { recursive: true });

export const db = new DatabaseSync(join(HUB_DIR, 'hub.db'));

db.exec(`
  PRAGMA journal_mode = WAL;
  PRAGMA foreign_keys = ON;

  CREATE TABLE IF NOT EXISTS profiles (
    id         TEXT PRIMARY KEY,
    machine_id TEXT NOT NULL,
    name       TEXT NOT NULL,
    kind       TEXT NOT NULL,
    config_dir TEXT,
    created_at INTEGER NOT NULL
  );

  CREATE TABLE IF NOT EXISTS sessions (
    id         TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    data       TEXT NOT NULL
  );

  -- Conversation content used to be stored here; it is now read from the agent
  DROP INDEX IF EXISTS items_by_seq;
  DROP TABLE IF EXISTS items;
`);

// Import from the pre-SQLite agents.json once
const legacy = join(HUB_DIR, 'agents.json');
if (existsSync(legacy)) {
  const data = JSON.parse(readFileSync(legacy, 'utf8')) as {
    profiles?: { id: string; machineId?: string; name: string; kind: string; configDir: string | null }[];
  };
  const insert = db.prepare('INSERT OR IGNORE INTO profiles (id, machine_id, name, kind, config_dir, created_at) VALUES (?, ?, ?, ?, ?, ?)');
  const now = Date.now();
  (data.profiles ?? []).forEach((p, i) => insert.run(p.id, p.machineId ?? 'local', p.name, p.kind, p.configDir, now + i));
  renameSync(legacy, `${legacy}.migrated`);
}
