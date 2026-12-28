# A database made by Alweice Hub 0.18.0

`hub.db` was created by the released 0.18.0 executable and has at least one row in every table. The
rows are made up; nothing comes from a real install. `src/store/upgrade_tests.rs` copies it, opens
the copy with the current code and checks that every row is still there.

Do not make it again with a newer version: it stands for the databases already installed.

## How it was made

In Git Bash, with everything in a new temp folder and the script below saved as `fill.py`:

```sh
T=$(mktemp -d)
gh release download v0.18.0 -R always0537/alweice-hub -p alweice-hub-x86_64-pc-windows-msvc.exe -D "$T/bin"
mkdir "$T/data"
printf 'fixture-password\nfixture-password\n' |
  HUB_DATA_DIR="$(cygpath -w "$T/data")" "$T/bin/alweice-hub-x86_64-pc-windows-msvc.exe" password set
uv run --no-project python -I fill.py "$(cygpath -w "$T/data/hub.db")"
```

SHA-256 of the executable, as in the release's `SHA256SUMS`:
`5b57a17f989eb8f1b6707d85594d102ac181fba97eb42cca160d2518bdf32979`.

`password set` creates the database at `schema_version` 29 and writes `auth` and `hub_meta`.
`fill.py` adds a row to each table that is still empty, and empties the WAL into `hub.db`:

```python
import sqlite3
import sys

ROWS = {
    "agents": {"id": "agent-1", "kind": "claude", "dir": None, "dir_key": "", "name": "Claude", "name_key": "claude"},
    "auth": {"id": 1, "password_hash": "hash"},
    "default_agent": {"id": 1, "agent_id": "agent-1"},
    "file_roots": {"folder_key": "/work/app", "path": "/work/app", "used": 1},
    "folders": {"cwd_key": "/work/app", "kind": "main", "repo_key": "/work/app/.git", "repo_name": "app", "repo_root": "/work/app", "subpath": None, "branch": "main", "head": None},
    "hub_meta": {"id": 1, "hub_id": "01KDHZZZZZZZZZZZZZZZZZZZZZ"},
    "login_sessions": {"id_hash": "a1" * 32, "expires_at": 1800000000, "extended_at": 1790000000, "device_id": "b2" * 16, "name": "Chrome on Windows", "created_at": 1790000000, "last_used_at": 1790000060, "unlock_failures": 2, "passkey_id": b"\x01\x02", "passkey_key": b"\x03\x04", "passkey_alg": -7, "passkey_count": 5},
    "machines": {"id": "machine-1", "name": "Build box", "target": "dev@build", "host_key_alias": "hub-machine-1", "remote_hub_id": "remote-1", "dedupe_key": "remote-1", "os": "linux", "sessions_cache": "[]", "created_at": 1790000000000, "trusted_build": "unknown"},
    "pictures": {"id": "c3" * 16, "session": "session-1", "title": "Plan", "path": "plan.html", "html": b"<p>plan</p>", "created_at": 1790000000000},
    "plugin_checks": {"marketplace_id": "market-1", "plugin": "notes", "commit_id": "d4" * 20, "result": '{"extras":[],"version":"1.0.0","skills":1,"mcp":{},"claudeOnlyText":false}'},
    "plugin_marketplaces": {"id": "market-1", "name": "example", "url": "https://github.com/example/plugins", "url_key": "github.com/example/plugins", "commit_id": "d4" * 20, "refreshed_at": 1790000000, "added_at": 1790000000},
    "plugin_pending": {"agent_id": "agent-1", "plugin": "Notes", "is_on": 1, "own": None, "had_ours": 0, "error": "offline"},
    "plugin_removals": {"plugin": "old-notes", "error": None},
    "plugin_settings": {"agent_id": "agent-1", "plugin": "Notes", "is_on": 1},
    "project_files": {"kind": "claude", "project_key": "/work/app/.git", "root": "/work/app", "written": "{}"},
    "project_switches": {"kind": "claude", "project_key": "/work/app/.git", "plugin": "Notes", "is_on": 0},
    "push_subscriptions": {"endpoint": "https://push.example/1", "p256dh": b"\x04" * 65, "auth": b"\x05" * 16, "id_hash": "a1" * 32, "gone": 0},
    "push_vapid": {"id": 1, "pkcs8": b"not a real key"},
    "recent_folders": {"agent_id": "agent-1", "folder_key": "/work/app", "path": "/work/app", "used": 1},
    "sessions": {"id": "session-1", "agent_id": "agent-1", "agent_session_id": "own-1", "cwd": "/work/app", "title": "Fix the login page 登入", "updated_at": 1790000000, "attention": "done", "pinned_at": 1790000001, "last_sent_at": 1790000002, "title_by_user": 1},
    "started": {"machine_id": "machine-1", "session_id": "session-9", "launch": "launch-1"},
    "transfer_discards": {"machine": "machine-1", "id": "transfer-1-0", "dest": "/srv/in"},
    "transfer_items": {"transfer": "transfer-1", "seq": 0, "top": "/work/app/a.txt", "rel": "", "kind": "file", "size": 12, "mtime": 1790000000000, "mode": 420, "target": None, "dest_rel": "a.txt", "answer": "keep", "state": "done", "error": None, "saved_as": "a (2).txt", "entry": None, "trash": 1},
    "transfer_placed": {"id": "transfer-2-0", "path": "/work/in/b.txt", "sha256": "e5" * 32, "at": 1790000000000},
    "transfers": {"id": "transfer-1", "op": "copy", "from_machine": "local", "to_machine": "machine-1", "dest": "/srv/in", "name": "a.txt", "count": 1, "state": "done", "wait": None, "files": 1, "done_files": 1, "bytes": 12, "done_bytes": 12, "failed": 0, "no_trash": None, "seq": 1, "at": 1790000000000, "ended": 1790000001000},
    "trash_items": {"id": "trash-1", "root": "/home/dev/.trash", "original": "/work/app/old.txt", "name": "old.txt", "kind": "file", "size": None, "at": 1790000000000, "reason": "deleted"},
    "trash_roots": {"root": "/home/dev/.trash"},
}

db = sqlite3.connect(sys.argv[1])
tables = [name for (name,) in db.execute(
    "SELECT name FROM sqlite_master WHERE type = 'table'"
    " AND name NOT LIKE 'sqlite_%' AND name <> 'schema_version' ORDER BY name"
)]
for table in tables:
    if db.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0] == 0:
        row = ROWS[table]
        marks = ", ".join("?" * len(row))
        db.execute(f"INSERT INTO {table} ({', '.join(row)}) VALUES ({marks})", list(row.values()))
db.commit()
print("checkpoint", db.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone())
print("schema_version", db.execute("SELECT version FROM schema_version").fetchall())
print("integrity", db.execute("PRAGMA integrity_check").fetchone()[0])
for table in tables:
    print(table, db.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0])
db.close()
```
