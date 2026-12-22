// The unsaved words of files being edited, kept in this browser (PRD-40, ADR-40-4): written to
// IndexedDB while the user types, gone once they are saved or given up. Signing out deletes the
// whole database; locking keeps it. Nothing here is ever sent anywhere.
//
// Transactions on one store run in the order they were made, so a word written before the file
// was saved cannot come back after its record was deleted. That holds as long as each is made at
// once, not after waiting for something else, which would also end a transaction already made.
//
// Each window keeps its own records, under an id that lasts as long as its `sessionStorage`. The
// windows of this address ask each other over a BroadcastChannel; who does not answer in time is
// taken for closed, though it may only be frozen by the browser: the words it left are copied,
// and its own record goes only once the copy was saved or given up.
//
// While a tab is being handed to another window (handoff.ts), the record of its file is kept under
// an id nobody uses, as if a closed window had left it: whatever happens to this page meanwhile,
// the words are found by the next window that opens the file.
import { effectScope, type EffectScope, onScopeDispose, watch } from 'vue'
import type { MachineId } from '../../api'
import { machinesState } from '../../machines'
import { tabs } from '../../workspace/tabs'
import { movedPath, pathKey } from '../path'
import { type Draft, type DraftHooks, restoreEdit, setDraftHooks, setKept } from './draftHooks'
import { editOf } from './edits'

export const DB_NAME = 'alweice-edits'
const STORE = 'drafts'
/** How long typing must pause before what is typed is kept. */
const PAUSE_MS = 300
/** The longest base (in UTF-16 code units) kept with the first words; a longer one waits. */
const BASE_LENGTH = 1024 * 1024
const BASE_MS = 3000
/** How long opening the database may take before files go on without it. */
const OPEN_MS = 3000
/** The sessionStorage key of this window's id. */
const WINDOW_KEY = 'alweice-window'
const CHANNEL = 'alweice-edits'
/** How long the other windows have to answer. */
const ANSWER_MS = 200

/** `[window, machine, path]`, the path as it was spelled when written. */
type Key = [string, MachineId, string]

/** Where words came from that another window left; nothing for a window's own. */
interface Copied {
  /** That window. */
  from?: string
  /**
   * The `at` its record had then. With another one it was written since, by a window that was only
   * frozen: those words are its own, and nobody else may delete them.
   */
  fromAt?: number
}
const copiedOf = ({ from, fromAt }: Copied): Copied =>
  from === undefined ? {} : { from, fromAt }

interface Stored extends Draft, Copied {}

/** A file whose unsaved words this window keeps. */
interface Kept extends Copied {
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

/** A file being handed to another window, and the id its record is kept under meanwhile. */
interface Handed {
  machine: MachineId
  path: string
  id: string
}
const handed = new Set<Handed>()
function handedOf(m: MachineId, path: string): Handed | undefined {
  const key = pathKey(m, path)
  return [...handed].find((h) => pathKey(h.machine, h.path) === key)
}

/** Nothing is kept before `startEdits`, nor after signing out. */
let on = false
/** This window's id; settled (`knowMe`) before anything is read or written. */
let me = ''

// The other windows

/** `ask` is the number of the question, repeated in its answer. */
type Message =
  /** Who uses window id `id`? `loaded`: the one asking would use it, and was loaded then. */
  | { type: 'who-is'; ask: string; id: string; loaded?: Loaded }
  | { type: 'i-am'; ask: string }
  /** Who has unsaved words of this file? */
  | { type: 'who-has'; ask: string; machine: MachineId; path: string }
  | { type: 'i-have'; ask: string }

let channel: BroadcastChannel | null = null
/** The questions waiting for an answer, by number. */
const asking = new Map<string, (answered: boolean) => void>()

/** `crypto.randomUUID` is only there on https and localhost. */
const randomId = () =>
  [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, '0')).join('')

/** Whether another window answers. Without BroadcastChannel none does. */
function askOthers(question: (ask: string) => Message): Promise<boolean> {
  const to = channel
  if (to === null) return Promise.resolve(false)
  const ask = randomId()
  return new Promise((resolve) => {
    const end = (answered: boolean) => {
      clearTimeout(timer)
      asking.delete(ask)
      resolve(answered)
    }
    const timer = setTimeout(() => end(false), ANSWER_MS)
    asking.set(ask, end)
    to.postMessage(question(ask))
  })
}

type Loaded = { at: number; nonce: string }
const isLater = (a: Loaded, b: Loaded) => (a.at === b.at ? a.nonce > b.nonce : a.at > b.at)

function heard({ data }: MessageEvent): void {
  const d = data as Message
  if (d?.type === 'i-am' || d?.type === 'i-have') {
    asking.get(d.ask)?.(true)
  } else if (d?.type === 'who-is' && d.id === (me || claim?.id)) {
    // Both being loaded: the one loaded later gives the id up, and does not claim it here.
    if (claim && d.loaded && isLater(claim, d.loaded)) claim.giveUp()
    else channel?.postMessage({ type: 'i-am', ask: d.ask } satisfies Message)
  } else if (d?.type === 'who-has') {
    const wanted = pathKey(d.machine, d.path)
    const mine = [...files.values()].some((f) => pathKey(f.machine, f.path) === wanted)
    // One being handed over is there for whoever opens it.
    if (mine && !handedOf(d.machine, d.path)) {
      channel?.postMessage({ type: 'i-have', ask: d.ask } satisfies Message)
    }
  }
}

const isOpen = (id: string) => askOthers((ask) => ({ type: 'who-is', ask, id }))
const othersHave = (machine: MachineId, path: string) =>
  askOthers((ask) => ({ type: 'who-has', ask, machine, path }))

function openChannel(): void {
  if (channel !== null || typeof BroadcastChannel !== 'function') return
  try {
    channel = new BroadcastChannel(CHANNEL)
    channel.onmessage = heard
  } catch {
    // The browser refuses it here: as without one.
  }
}

/** While it is not known whether the id found is this window's: it, and when this one asked. */
let claim: { id: string; at: number; nonce: string; giveUp: () => void } | null = null
let knowing: Promise<void> | null = null

function newId(): string {
  const id = randomId()
  try {
    sessionStorage.setItem(WINDOW_KEY, id)
  } catch {
    // Not there after a reload: then its records are another window's.
  }
  return id
}

/** Settles `me`, once for each time the page is loaded. */
function knowMe(): Promise<void> {
  knowing ??= (async () => {
    let id: string | null = null
    try {
      id = sessionStorage.getItem(WINDOW_KEY)
    } catch {
      // As a new window.
    }
    if (id) {
      // Loaded again, or a copy of another tab: browsers copy its `sessionStorage` too.
      let givenUp = false
      const mine = { id, at: Date.now(), nonce: randomId(), giveUp: () => (givenUp = true) }
      claim = mine
      const loaded = { at: mine.at, nonce: mine.nonce }
      const used = await askOthers((ask) => ({ type: 'who-is', ask, id: mine.id, loaded }))
      // Closed meanwhile (tests).
      if (claim !== mine) return
      claim = null
      if (used || givenUp) id = null
    }
    me = id || newId()
  })()
  return knowing
}

// The database

type Use = (db: IDBDatabase | null) => void

let db: IDBDatabase | null = null
/** The newest attempt to open it, until it is answered. */
interface Opening {
  /** Who waits for it; `null` once it took too long, and nobody waits any more. */
  uses: Use[] | null
  timer: ReturnType<typeof setTimeout> | undefined
}
let opening: Opening | null = null

function close(): void {
  db?.close()
  db = null
}

/** Whoever waits goes on without the database. */
function giveUp(o: Opening): void {
  clearTimeout(o.timer)
  o.timer = undefined
  const { uses } = o
  o.uses = null
  for (const use of uses ?? []) use(null)
}

/** Calls `use` with the database, at once when it is open; with `null` when it cannot be had. */
function withDb(use: Use): void {
  if (db) return use(db)
  if (opening?.uses) {
    opening.uses.push(use)
    return
  }
  // It took too long before: nobody waits as long again, but it is tried again.
  const late = opening !== null
  if (late) use(null)
  if (late && opening?.timer !== undefined) return
  const o: Opening = { uses: late ? null : [use], timer: undefined }
  opening = o
  // A window that does not let go of its connection holds up deleting the database (signing out),
  // and that holds up every attempt to open it, without a word.
  o.timer = setTimeout(() => giveUp(o), OPEN_MS)
  const end = (got: IDBDatabase | null) => {
    // Overtaken by another attempt, or signed out since.
    if (opening !== o) {
      got?.close()
      return
    }
    opening = null
    clearTimeout(o.timer)
    db = got
    if (o.uses) for (const u of o.uses) u(got)
    // What was typed meanwhile could not be written.
    else if (got) for (const f of files.values()) write(f)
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
      end(got)
    }
    req.onerror = () => end(null)
  } catch {
    // No IndexedDB, or the browser refuses it here.
    end(null)
  }
}

/**
 * Runs `run` in one transaction, once `me` is known; `done` hears whether everything in it was
 * done.
 */
function transact(
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore) => void,
  done: (ok: boolean) => void = () => {},
  again = true,
): void {
  if (!on) return done(false)
  if (me === '') {
    void knowMe().then(() => transact(mode, run, done, again))
    return
  }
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

// Reading

/** What `read` finds; `otherwise` when the database cannot be read. */
function query<T>(
  mode: IDBTransactionMode,
  read: (store: IDBObjectStore, found: (value: T) => void) => void,
  otherwise: T,
): Promise<T> {
  return new Promise((resolve) => {
    let value = otherwise
    transact(
      mode,
      (store) => read(store, (v) => (value = v)),
      // What was read holds, also when what was to be written then could not be.
      () => resolve(value),
    )
  })
}

type Found = { key: Key; draft: Stored }

/** Every record of this window; `null` when they cannot be read. */
const readOwn = () =>
  query<Found[] | null>('readonly', (store, found) => {
    const mine = IDBKeyRange.bound([me], [me, []])
    const keys = store.getAllKeys(mine)
    const drafts = store.getAll(mine)
    drafts.onsuccess = () =>
      found(keys.result.map((key, i) => ({ key: key as Key, draft: drafts.result[i] as Stored })))
  }, null)

/** Calls `use` with the keys of a file's records, of any window and however its path is spelled. */
function keysOf(store: IDBObjectStore, m: MachineId, path: string, use: (keys: Key[]) => void) {
  const req = store.getAllKeys()
  req.onsuccess = () => {
    const wanted = pathKey(m, path)
    use((req.result as Key[]).filter((k) => k[1] === m && pathKey(m, k[2]) === wanted))
  }
}

/** Calls `use` with the record window `id` has of a file, if any. */
function recordOf(
  store: IDBObjectStore,
  id: string,
  m: MachineId,
  path: string,
  use: (key: Key, draft: Stored) => void,
): void {
  keysOf(store, m, path, (keys) => {
    const key = keys.find((k) => k[0] === id)
    if (key === undefined) return
    const req = store.get(key)
    req.onsuccess = () => use(key, req.result as Stored)
  })
}

/** This window's record of a file, unless it is a settled one, and else whether others have any. */
const readFile = (m: MachineId, path: string) =>
  query<{ own: Found | null; others: boolean }>('readonly', (store, found) => {
    keysOf(store, m, path, (keys) => {
      const key = keys.find((k) => k[0] === me)
      if (key === undefined) return found({ own: null, others: keys.length > 0 })
      const req = store.get(key)
      req.onsuccess = () => {
        const draft = req.result as Stored
        if (isSettled(draft)) found({ own: null, others: true })
        else found({ own: { key, draft }, others: false })
      }
    })
  }, { own: null, others: false })

/**
 * Copies the newest record other windows left of a file, as this window's own. Asked for once no
 * window has the file: what was settled, but not to the end, is deleted now.
 */
const copyNewest = (x: Finding) =>
  query<Stored | null>('readwrite', (store, found) => {
    keysOf(store, x.machine, x.path, (keys) => {
      const left = new Map<string, Found>()
      keys.forEach((key, i) => {
        const req = store.get(key)
        req.onsuccess = () => {
          left.set(key[0], { key, draft: req.result as Stored })
          if (i === keys.length - 1) choose()
        }
      })
      const choose = () => {
        for (const { draft } of [...left.values()].filter((l) => isSettled(l.draft))) {
          let copy: Copied = draft
          while (copy.from !== undefined) {
            const source = left.get(copy.from)
            if (!source || source.draft.at !== copy.fromAt) break
            left.delete(copy.from)
            store.delete(source.key)
            copy = source.draft
          }
        }
        let newest: Stored | null = null
        for (const [id, { key, draft }] of left) {
          if (isSettled(draft)) store.delete(key)
          else if (newest === null || draft.at > newest.at) {
            newest = { ...draft, from: id, fromAt: draft.at }
          }
        }
        if (newest === null) return
        found(newest)
        store.put(newest, [me, x.machine, x.path] satisfies Key)
      }
    })
  }, null)

// Writing

const keyOf = (f: Kept): Key => [me, f.machine, f.path]

function stopTimers(f: Kept): void {
  clearTimeout(f.timer)
  clearTimeout(f.baseTimer)
  f.timer = undefined
  f.baseTimer = undefined
}

/** `was`: gives the window id the record had until now, when that is another one. */
function write(f: Kept, was?: () => string): void {
  clearTimeout(f.timer)
  f.timer = undefined
  // Whose it is as of now: this may run only once the database is open.
  const id = handedOf(f.machine, f.path)?.id
  const d = f.now()
  const record: Stored = {
    base: f.withBase ? d.base : null,
    baseHash: d.baseHash,
    encoding: d.encoding,
    picked: d.picked,
    bom: d.bom,
    eol: d.eol,
    changes: d.changes,
    sent: d.sent,
    at: d.at,
    ...copiedOf(f),
  }
  transact(
    'readwrite',
    (store) => {
      if (was) store.delete([was(), f.machine, f.path] satisfies Key)
      store.put(record, [id ?? me, f.machine, f.path] satisfies Key)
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
  if (!f.withBase) waitForBase(f)
}

function waitForBase(f: Kept): void {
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

/**
 * Kept in place of words that were copied from another window and are saved or given up, until
 * that window's record may go: the page may be gone before, or a third window have words of the
 * file, and then that record would be offered again. It has no words, only where they came from.
 */
const settledCopy = (copied: Copied): Stored => ({
  base: null,
  baseHash: '',
  encoding: 'utf-8',
  picked: false,
  bom: false,
  eol: 'lf',
  changes: [],
  sent: null,
  at: Date.now(),
  ...copiedOf(copied),
})
/** By its having no words: an empty `baseHash` is also that of a file that was deleted. */
const isSettled = (d: Stored) =>
  d.sent === null && Array.isArray(d.changes) && d.changes.length === 0

/** A copy that is settled, as long as `settledCopy` is kept for it. */
interface Leaving extends Copied {
  machine: MachineId
  path: string
}
const leaving = new Set<Leaving>()
const leavingOf = (m: MachineId, path: string) =>
  [...leaving].filter((l) => l.machine === m && l.path === path)

/** Deletes a record of this window, and in time the one its words were copied from. */
async function forgetRecord(key: Key, copied: Copied): Promise<void> {
  const remove = () =>
    transact('readwrite', (store) => {
      store.delete(key)
      // As in `write`: loaded again right away, the page would find the words given up.
      store.transaction.commit()
    })
  if (copied.from === undefined) return remove()
  transact(
    'readwrite',
    (store) => {
      store.put(settledCopy(copied), key)
      store.transaction.commit()
    },
    (ok) => {
      if (!ok) remove()
    },
  )
  for (const old of leavingOf(key[1], key[2])) leaving.delete(old)
  const l: Leaving = { machine: key[1], path: key[2], ...copiedOf(copied) }
  leaving.add(l)
  // The window taken for closed may be back. Whoever it is, this is tried again when the file is
  // opened, or this page loaded, the next time.
  if (await othersHave(l.machine, l.path)) return
  leaving.delete(l)
  await query<null>('readwrite', (store) => {
    const removeSource = ({ from, fromAt }: Copied) => {
      if (from === undefined) return
      recordOf(store, from, l.machine, l.path, (k, left) => {
        if (left.at !== fromAt) return
        store.delete(k)
        // That one may have been a copy too, never settled by its window.
        removeSource(left)
      })
    }
    recordOf(store, me, l.machine, l.path, (k, own) => {
      // Typed in again since, it is a record of its own.
      if (isSettled(own)) store.delete(k)
    })
    removeSource(copied)
  }, null)
}

/** The file goes on from `draft`, a record of this window. */
function goesOn(m: MachineId, path: string, draft: Stored): void {
  const before = files.get(fileKey(m, path))
  if (before) stopTimers(before)
  const f: Kept = {
    machine: m,
    path,
    now: () => draft,
    baseHash: draft.baseHash,
    sent: draft.sent,
    ...copiedOf(draft),
    // One already written must not be taken out again.
    withBase: draft.base !== null,
  }
  files.set(fileKey(m, path), f)
  if (!f.withBase) waitForBase(f)
}

/** A file being opened, until it is known whether there are words of it. */
interface Finding {
  machine: MachineId
  path: string
  closed: boolean
  /** Closed by handing it over: what is found is left under this id. */
  left?: string
}
const finding = new Set<Finding>()
const beingFound = (m: MachineId, path: string) =>
  [...finding].filter((x) => x.machine === m && x.path === path)

async function find(x: Finding): Promise<Draft | null> {
  await reading
  await Promise.all(moving)
  const { own, others } = await readFile(x.machine, x.path)
  if (own !== null && own.key[2] !== x.path) {
    transact('readwrite', (store) => move(store, me, x.machine, own.key[2], x.path))
  }
  let draft = own?.draft ?? null
  if (others && !(await othersHave(x.machine, x.path))) {
    // Renamed while it was asked: found under the new path once that is done.
    await Promise.all(moving)
    if (!x.closed && x.left === undefined) draft = await copyNewest(x)
  }
  if (draft === null || !on) return null
  const id = x.left ?? handedOf(x.machine, x.path)?.id
  if (id !== undefined) giveTo(x.machine, x.path, () => me, () => id)
  if (x.left !== undefined) return null
  if (x.closed) {
    void forgetRecord([me, x.machine, x.path], draft)
    return null
  }
  goesOn(x.machine, x.path, draft)
  return draft
}

const hooks: DraftHooks = {
  async find(m, path) {
    const x = { machine: m, path, closed: false }
    finding.add(x)
    const draft = await find(x)
    finding.delete(x)
    return draft
  },
  changed(m, path, now) {
    if (!on) return
    const d = now()
    let f = files.get(fileKey(m, path))
    if (!f) {
      // Typed in right after a copy was settled: that is still to be ended with this one, too.
      f = {
        machine: m,
        path,
        now,
        baseHash: d.baseHash,
        sent: null,
        withBase: true,
        ...copiedOf(leavingOf(m, path)[0] ?? {}),
      }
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
    for (const x of beingFound(m, path)) x.closed = true
    const h = handedOf(m, path)
    if (h) handed.delete(h)
    const f = files.get(fileKey(m, path))
    if (f) {
      stopTimers(f)
      files.delete(fileKey(m, path))
      void forgetRecord(keyOf(f), f)
    }
    if (h) {
      transact('readwrite', (store) => {
        recordOf(store, h.id, m, path, (key) => store.delete(key))
      })
    }
  },
  moved(m, from, to) {
    for (const x of beingFound(m, from)) x.path = to
    for (const l of leavingOf(m, from)) l.path = to
    const f = files.get(fileKey(m, from))
    if (f) {
      files.delete(fileKey(m, from))
      f.path = to
      files.set(fileKey(m, to), f)
    }
    const h = handedOf(m, from)
    if (h) h.path = to
    transact('readwrite', (store) => move(store, h?.id ?? me, m, from, to))
    retargetDrafts(m, from, to)
  },
}

/** The renames whose records left by closed windows are not moved yet. */
const moving = new Set<Promise<void>>()

/**
 * `from` on machine `m` became `to`: what closed windows left of it, and of everything in it,
 * goes along, whether or not this window has a tab of it.
 */
export function retargetDrafts(m: MachineId, from: string, to: string): void {
  const done = moveLeft(m, from, to).finally(() => moving.delete(done))
  moving.add(done)
}

/** The windows still open move their own, and this one only what is settled: that has no tab. */
async function moveLeft(m: MachineId, from: string, to: string): Promise<void> {
  const under = (keys: Key[]) =>
    keys.flatMap((key) => {
      const path = key[1] === m ? movedPath(m, key[2], from, to) : null
      return path === null || path === key[2] ? [] : [{ key, path }]
    })
  const keys = await query<Key[]>('readonly', (store, found) => {
    const req = store.getAllKeys()
    req.onsuccess = () => found(req.result as Key[])
  }, [])
  const ids = [...new Set(under(keys).map(({ key }) => key[0]))]
  if (ids.length === 0) return
  const open = await Promise.all(ids.map((id) => id !== me && isOpen(id)))
  const mine = new Set(ids.filter((_, i) => !open[i]))
  for (const l of leaving) {
    if (l.machine === m) l.path = movedPath(m, l.path, from, to) ?? l.path
  }
  for (const h of handed) {
    if (h.machine === m) h.path = movedPath(m, h.path, from, to) ?? h.path
  }
  await query<null>('readwrite', (store) => {
    const req = store.getAllKeys()
    req.onsuccess = () => {
      for (const { key, path } of under(req.result as Key[])) {
        if (!mine.has(key[0])) continue
        const got = store.get(key)
        got.onsuccess = () => {
          const draft = got.result as Stored
          if (key[0] === me && !isSettled(draft)) return
          store.delete(key)
          const target: Key = [key[0], m, path]
          const there = store.get(target)
          there.onsuccess = () => {
            const words = there.result as Stored | undefined
            // One without words does not take the place of those of a file deleted there.
            if (isSettled(draft) && words && !isSettled(words)) return
            store.put(draft, target)
          }
        }
      }
    }
  }, null)
}

/**
 * Moves window `id`'s record of a file, with the one it was copied from: that is found by the path
 * once this one is settled.
 */
function move(
  store: IDBObjectStore,
  id: string,
  m: MachineId,
  from: string,
  to: string,
  moved: string[] = [],
): void {
  recordOf(store, id, m, from, (key, draft) => {
    store.delete(key)
    store.put(draft, [id, m, to] satisfies Key)
    // Two windows may have copied from each other, and `from` finds `to` when only its case is
    // another one.
    const done = [...moved, id]
    if (draft.from !== undefined && !done.includes(draft.from)) {
      move(store, draft.from, m, from, to, done)
    }
  })
}

// Handing a file to another window

/** The record window `from` has of a file is window `to`'s from now on. */
function giveTo(m: MachineId, path: string, from: () => string, to: () => string): void {
  transact('readwrite', (store) => {
    recordOf(store, from(), m, path, (key, draft) => {
      // What is settled has no words, and is this window's to end.
      if (isSettled(draft)) return
      store.delete(key)
      store.put(draft, [to(), m, key[2]] satisfies Key)
    })
  })
}

/** Keeps the record of a file as one that a closed window left, until one of the next three. */
export function handOver(m: MachineId, path: string): void {
  const id = randomId()
  handed.add({ machine: m, path, id })
  const f = files.get(fileKey(m, path))
  if (f) write(f, () => me)
  // It may not be read yet.
  else giveTo(m, path, () => me, () => id)
}

/** The file stays here: its record is this window's again. */
export function takeBack(m: MachineId, path: string): void {
  const h = handedOf(m, path)
  if (!h) return
  handed.delete(h)
  const f = files.get(fileKey(m, path))
  if (f) write(f, () => h.id)
  else giveTo(m, path, () => h.id, () => me)
}

/** The file went without its words: they wait for the window that opens it. */
export function leaveBehind(m: MachineId, path: string): void {
  const h = handedOf(m, path)
  if (!h) return
  for (const x of beingFound(m, path)) x.left = h.id
  const f = files.get(fileKey(m, path))
  if (f) {
    if (f.timer !== undefined) write(f)
    stopTimers(f)
    files.delete(fileKey(m, path))
  }
  handed.delete(h)
}

/**
 * Writes what is unsaved of a file at once, with its base however long: the window it came from
 * deletes its own record next.
 */
export function writeNow(m: MachineId, path: string): void {
  const f = files.get(fileKey(m, path))
  if (!f) return
  stopTimers(f)
  f.withBase = true
  write(f)
}

/** Keeps `draft` of a file whose Hub cannot take it now, as `writeNow` does. */
export function keepDraft(m: MachineId, path: string, draft: Draft): void {
  if (!on) return
  goesOn(m, path, draft)
  writeNow(m, path)
}

// Starting and ending

let scope: EffectScope | null = null

/** Settles once this window's records were read and their files are there again. Never rejects. */
let reading: Promise<void> = Promise.resolve()

const isGone = (m: MachineId) =>
  m !== 'local' && machinesState.loaded && !machinesState.order.includes(m)

/** Deletes what any window kept of the machines that were removed. */
function forgetMachines(): void {
  // Locked or not read yet, the list is empty: that says nothing.
  if (!on || !machinesState.loaded) return
  const there = new Set(machinesState.order)
  transact('readwrite', (store) => {
    const keys = store.getAllKeys()
    keys.onsuccess = () => {
      for (const key of keys.result as Key[]) if (!there.has(key[1])) store.delete(key)
    }
  })
}

async function restore(): Promise<void> {
  const own = await readOwn()
  if (!on) return
  if (own === null) {
    // There may be some all the same. Under a new id nothing typed from now on is written over
    // them; they are found as those of a closed window.
    if (files.size === 0) me = newId()
    return
  }
  const open = new Set(
    tabs.value.flatMap((t) => (t.kind === 'file' ? [pathKey(t.machine, t.path)] : [])),
  )
  for (const { key, draft } of own) {
    const [, m, path] = key
    if (files.has(fileKey(m, path)) || handedOf(m, path)) continue
    if (isSettled(draft)) {
      void forgetRecord(key, draft)
      continue
    }
    if (!open.has(pathKey(m, path)) || isGone(m)) {
      // A closed tab leaves nothing behind (decision 20): its record could not be deleted then.
      void forgetRecord(key, draft)
      continue
    }
    // One that is being opened asks for it itself (`find`); one whose Hub cannot edit does not
    // until it can, but its words go with its tab all the same.
    const doc = editOf(m, path)
    const waits = doc?.readonly === 'outdated' && beingFound(m, path).length === 0
    if (doc === null || waits) goesOn(m, path, draft)
    restoreEdit(m, path, draft)
  }
}

/** Follows the page being left and the machines, for as long as the page lives. */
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
    watch(() => [machinesState.loaded, ...machinesState.order].join('\u0000'), forgetMachines)
  })
}

/**
 * Signed in and not locked, the tabs there: from now on what is unsaved is kept, and what this
 * window kept before is there again. Called on every unlock; a file already open stays as it is.
 * Never rejects.
 */
export function startEdits(): Promise<void> {
  on = true
  // Before anything is awaited: a file opened from now on waits for its record.
  setDraftHooks(hooks)
  openChannel()
  follow()
  forgetMachines()
  reading = restore()
  return reading
}

/** Settles once the files with words of this window have their `EditDoc`. Never rejects. */
export const draftsRead = (): Promise<void> => reading

function forget(): void {
  on = false
  for (const f of files.values()) stopTimers(f)
  files.clear()
  handed.clear()
  const unopened = opening
  opening = null
  close()
  if (unopened) giveUp(unopened)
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
  channel?.close()
  channel = null
  asking.clear()
  leaving.clear()
  claim = null
  knowing = null
  me = ''
  setDraftHooks(null)
}
