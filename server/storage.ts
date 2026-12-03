// The Hub writes only here, never into an agent's config folder.
import { existsSync, mkdirSync, readFileSync, renameSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { HUB_DIR } from './config.ts';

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

  CREATE TABLE IF NOT EXISTS machines (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    target     TEXT NOT NULL,
    port       INTEGER,
    os         TEXT NOT NULL DEFAULT 'linux',
    color      TEXT NOT NULL,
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

const profileColumns = (db.prepare('PRAGMA table_info(profiles)').all() as { name: string }[]).map((c) => c.name);
if (!profileColumns.includes('default_model')) db.exec('ALTER TABLE profiles ADD COLUMN default_model TEXT');
if (!profileColumns.includes('known_models')) db.exec('ALTER TABLE profiles ADD COLUMN known_models TEXT');
const machineColumns = (db.prepare('PRAGMA table_info(machines)').all() as { name: string }[]).map((c) => c.name);
if (!machineColumns.includes('os')) db.exec("ALTER TABLE machines ADD COLUMN os TEXT NOT NULL DEFAULT 'linux'");

// Agents registered before known_models existed take the list from their latest conversation
{
  const rows = db
    .prepare('SELECT s.profile_id, s.data FROM sessions s JOIN profiles p ON p.id = s.profile_id WHERE p.known_models IS NULL ORDER BY s.updated_at DESC')
    .all() as { profile_id: string; data: string }[];
  const fill = db.prepare('UPDATE profiles SET known_models = ? WHERE id = ? AND known_models IS NULL');
  for (const r of rows) {
    const models = (JSON.parse(r.data) as { models?: unknown[] }).models;
    if (models?.length) fill.run(JSON.stringify(models), r.profile_id);
  }
}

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
