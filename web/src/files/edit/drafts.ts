// The unsaved words of files being edited, kept in this browser (PRD-40, ADR-40-4): written to
// IndexedDB while the user types, gone once they are saved or given up. Signing out deletes the
// whole database; locking keeps it. Nothing here is ever sent anywhere.
//
// Transactions on one store run in the order they were made, so a word written before the file
// was saved cannot come back after its record was deleted. That holds as long as each is made at
// once, not after waiting for something else, which would also end a transaction already made.
import { effectScope, type EffectScope, onScopeDispose } from 'vue'
import type { MachineId } from '../../api'
import { type Draft, type DraftHooks, setDraftHooks, setKept } from './draftHooks'

export const DB_NAME = 'alweice-edits'
const STORE = 'drafts'
/** How long typing must pause before what is typed is kept. */
const PAUSE_MS = 300
/** The longest base (in UTF-16 code units) kept with the first words; a longer one waits. */
const BASE_LENGTH = 1024 * 1024
const BASE_MS = 3000

/** `[window, machine, path]`, the path as it was spelled when written. */
type Key = [string, MachineId, string]

/** A file whose unsaved words this window keeps. */
interface Kept {
  machine: MachineId
  path: string
  now: () => Draft
  baseHash: string
  sent: unknown | null
  /** The base may be written: it is short, or was not saved for long enough. */
  withBase: boolean
  baseTimer?: ReturnType<typeof setTimeout>
  /** Runs while the user is typing. */
  timer?: ReturnType<typeof setTimeout>
}

/** By `fileKey`. */
const files = new Map<string, Kept>()
/** The hooks give a file's path always spelled the same. */
const fileKey = (m: MachineId, path: string) => `${m}\u0000${path}`
const isKept = (f: Kept) => files.get(fileKey(f.machine, f.path)) === f

/** Nothing is kept before `startEdits`, nor after signing out. */
let on = false
const me = 'window'

// The database

type Use = (db: IDBDatabase | null) => void

let db: IDBDatabase | null = null
/** Who waits for the database while it opens; `null` while it does not. */
let waiting: Use[] | null = null

function close(): void {
  db?.close()
  db = null
}

/** Calls `use` with the database, at once when it is open; with `null` when it cannot be had. */
function withDb(use: Use): void {
  if (db) return use(db)
  if (waiting) {
    waiting.push(use)
    return
  }
  const mine = [use]
  waiting = mine
  const opened = (got: IDBDatabase | null) => {
    if (waiting !== mine) {
      got?.close()
      return
    }
    waiting = null
    db = got
    for (const u of mine) u(got)
  }
  try {
    const req = indexedDB.open(DB_NAME, 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE)
    req.onsuccess = () => {
      const got = req.result
      // Another window signs out: it cannot delete the database while this one has it open.
      got.onversionchange = () => {
        got.close()
        if (db === got) db = null
      }
      got.onclose = () => {
        if (db === got) db = null
      }
      opened(got)
    }
    req.onerror = () => opened(null)
  } catch {
    // No IndexedDB, or the browser refuses it here.
    opened(null)
  }
}

/** Runs `run` in one transaction; `done` hears whether everything in it was done. */
function transact(
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore) => void,
  done: (ok: boolean) => void = () => {},
  again = true,
): void {
  if (!on) return done(false)
  withDb((d) => {
    if (d === null) return done(false)
    let tx: IDBTransaction
    try {
      tx = d.transaction(STORE, mode)
    } catch {
      // The browser may close a connection without saying so.
      if (db === d) db = null
      if (again) transact(mode, run, done, false)
      else done(false)
      return
    }
    tx.oncomplete = () => done(true)
    tx.onabort = () => done(false)
    try {
      run(tx.objectStore(STORE))
    } catch {
      try {
        tx.abort()
      } catch {
        // It is over already.
      }
    }
  })
}

const keyOf = (f: Kept): Key => [me, f.machine, f.path]

// Writing

function stopTimers(f: Kept): void {
  clearTimeout(f.timer)
  clearTimeout(f.baseTimer)
  f.timer = undefined
  f.baseTimer = undefined
}

function write(f: Kept): void {
  clearTimeout(f.timer)
  f.timer = undefined
  const d = f.now()
  const record: Draft = {
    base: f.withBase ? d.base : null,
    baseHash: d.baseHash,
    encoding: d.encoding,
    picked: d.picked,
    bom: d.bom,
    eol: d.eol,
    changes: d.changes,
    sent: d.sent,
    at: d.at,
  }
  transact(
    'readwrite',
    (store) => {
      store.put(record, keyOf(f))
      // A page going away may not live to see the answer that would end the transaction.
      store.transaction.commit()
    },
    (ok) => {
      if (isKept(f)) setKept(f.machine, f.path, ok)
    },
  )
}

/** The base is another one: a long one waits again until it was not saved for a while. */
function newBase(f: Kept, d: Draft): void {
  clearTimeout(f.baseTimer)
  f.baseTimer = undefined
  f.baseHash = d.baseHash
  f.withBase = d.base === null || d.base.length <= BASE_LENGTH
  if (f.withBase) return
  f.baseTimer = setTimeout(() => {
    f.baseTimer = undefined
    f.withBase = true
    // While the user is typing, their next pause writes it.
    if (f.timer === undefined) write(f)
  }, BASE_MS)
}

function writeWaiting(): void {
  for (const f of files.values()) if (f.timer !== undefined) write(f)
}

const hooks: DraftHooks = {
  find: async () => null,
  changed(m, path, now) {
    if (!on) return
    const d = now()
    let f = files.get(fileKey(m, path))
    if (!f) {
      f = { machine: m, path, now, baseHash: d.baseHash, sent: null, withBase: true }
      files.set(fileKey(m, path), f)
      newBase(f, d)
    }
    f.now = now
    // What was sent is what tells, after a reload, a save that arrived from what others wrote.
    const atOnce = d.sent !== f.sent || d.baseHash !== f.baseHash
    if (d.baseHash !== f.baseHash) newBase(f, d)
    f.sent = d.sent
    clearTimeout(f.timer)
    if (atOnce) write(f)
    else f.timer = setTimeout(() => write(f), PAUSE_MS)
  },
  cleared(m, path) {
    const f = files.get(fileKey(m, path))
    if (!f) return
    stopTimers(f)
    files.delete(fileKey(m, path))
    transact('readwrite', (store) => store.delete(keyOf(f)))
  },
  moved(m, from, to) {
    const f = files.get(fileKey(m, from))
    if (!f) return
    files.delete(fileKey(m, from))
    f.path = to
    files.set(fileKey(m, to), f)
    transact('readwrite', (store) => move(store, [me, m, from], [me, m, to]))
  },
}

function move(store: IDBObjectStore, from: Key, to: Key): void {
  const req = store.get(from)
  req.onsuccess = () => {
    if (req.result === undefined) return
    store.delete(from)
    store.put(req.result, to)
  }
}

// Starting and ending

let scope: EffectScope | null = null

/** Follows the page being left for as long as it lives. */
function follow(): void {
  if (scope) return
  scope = effectScope(true)
  scope.run(() => {
    const hidden = () => {
      if (document.visibilityState === 'hidden') writeWaiting()
    }
    window.addEventListener('pagehide', writeWaiting)
    document.addEventListener('visibilitychange', hidden)
    onScopeDispose(() => {
      window.removeEventListener('pagehide', writeWaiting)
      document.removeEventListener('visibilitychange', hidden)
    })
  })
}

/** Signed in and not locked: from now on what is unsaved is kept. Never rejects. */
export async function startEdits(): Promise<void> {
  on = true
  setDraftHooks(hooks)
  follow()
}

function forget(): void {
  on = false
  for (const f of files.values()) stopTimers(f)
  files.clear()
  const unopened = waiting ?? []
  waiting = null
  close()
  for (const use of unopened) use(null)
}

/** Signed out: deletes the whole database, also what other windows kept. */
export function clearEditDrafts(): void {
  forget()
  try {
    indexedDB.deleteDatabase(DB_NAME)
  } catch {
    // No IndexedDB: nothing was kept.
  }
}

/** As a page that is closed; what is in the database stays (tests). */
export function resetDrafts(): void {
  forget()
  scope?.stop()
  scope = null
  setDraftHooks(null)
}
