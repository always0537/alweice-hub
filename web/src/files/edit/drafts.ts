// IndexedDB runs the transactions on one store in the order they were made, and ends one that
// waits for anything else.
import { effectScope, type EffectScope, onScopeDispose, watch } from 'vue'
import type { MachineId } from '../../api'
import { machinesState } from '../../machines'
import { isLater, type Loaded, openTalk, randomId, type Talk } from '../../windows/ask'
import { tabs } from '../../workspace/tabs'
import { movedPath, pathKey } from '../path'
import { type Draft, type DraftHooks, restoreEdit, setDraftHooks, setKept } from './draftHooks'
import { editOf } from './edits'

export const DB_NAME = 'alweice-edits'
const STORE = 'drafts'
const PAUSE_MS = 300
const BASE_LENGTH = 1024 * 1024
const BASE_MS = 3000
const OPEN_MS = 3000
const WINDOW_KEY = 'alweice-window'
const CHANNEL = 'alweice-edits'

type Key = [string, MachineId, string]

interface Copied {
  from?: string
  /** Another `at` now: that window was only frozen by the browser, and has written since. */
  fromAt?: number
}
const copiedOf = ({ from, fromAt }: Copied): Copied =>
  from === undefined ? {} : { from, fromAt }

interface Stored extends Draft, Copied {}

interface Kept extends Copied {
  machine: MachineId
  path: string
  now: () => Draft
  baseHash: string
  sent: unknown | null
  withBase: boolean
  baseTimer?: ReturnType<typeof setTimeout>
  timer?: ReturnType<typeof setTimeout>
}

const files = new Map<string, Kept>()
const fileKey = (m: MachineId, path: string) => `${m}\u0000${path}`
const isKept = (f: Kept) => files.get(fileKey(f.machine, f.path)) === f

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

let on = false
let me = ''

type Message =
  | { type: 'who-is'; ask: string; id: string; loaded?: Loaded }
  | { type: 'i-am'; ask: string }
  | { type: 'who-has'; ask: string; machine: MachineId; path: string }
  | { type: 'i-have'; ask: string }

let talk: Talk | null = null
const post = (message: Message) => talk?.post(message)
const askOthers = (question: (ask: string) => Message): Promise<boolean> =>
  talk?.askOthers(question) ?? Promise.resolve(false)

function heard(data: unknown): void {
  const d = data as Message
  if (d?.type === 'i-am' || d?.type === 'i-have') {
    talk?.answered(d.ask)
  } else if (d?.type === 'who-is' && d.id === (me || claim?.id)) {
    if (claim && d.loaded && isLater(claim, d.loaded)) claim.giveUp()
    else post({ type: 'i-am', ask: d.ask })
  } else if (d?.type === 'who-has') {
    const wanted = pathKey(d.machine, d.path)
    const mine = [...files.values()].some((f) => pathKey(f.machine, f.path) === wanted)
    if (mine && !handedOf(d.machine, d.path)) post({ type: 'i-have', ask: d.ask })
  }
}

const isOpen = (id: string) => askOthers((ask) => ({ type: 'who-is', ask, id }))
const othersHave = (machine: MachineId, path: string) =>
  askOthers((ask) => ({ type: 'who-has', ask, machine, path }))

let claim: { id: string; at: number; nonce: string; giveUp: () => void } | null = null
let knowing: Promise<void> | null = null

function newId(): string {
  const id = randomId()
  try {
    sessionStorage.setItem(WINDOW_KEY, id)
  } catch {
  }
  return id
}

function knowMe(): Promise<void> {
  knowing ??= (async () => {
    let id: string | null = null
    try {
      id = sessionStorage.getItem(WINDOW_KEY)
    } catch {
    }
    if (id) {
      // Browsers copy a tab's `sessionStorage` when the tab is duplicated.
      let givenUp = false
      const mine = { id, at: Date.now(), nonce: randomId(), giveUp: () => (givenUp = true) }
      claim = mine
      const loaded = { at: mine.at, nonce: mine.nonce }
      const used = await askOthers((ask) => ({ type: 'who-is', ask, id: mine.id, loaded }))
      if (claim !== mine) return
      claim = null
      if (used || givenUp) id = null
    }
    me = id || newId()
  })()
  return knowing
}

type Use = (db: IDBDatabase | null) => void

let db: IDBDatabase | null = null
interface Opening {
  uses: Use[] | null
  timer: ReturnType<typeof setTimeout> | undefined
}
let opening: Opening | null = null

function close(): void {
  db?.close()
  db = null
}

function giveUp(o: Opening): void {
  clearTimeout(o.timer)
  o.timer = undefined
  const { uses } = o
  o.uses = null
  for (const use of uses ?? []) use(null)
}

function withDb(use: Use): void {
  if (db) return use(db)
  if (opening?.uses) {
    opening.uses.push(use)
    return
  }
  const late = opening !== null
  if (late) use(null)
  if (late && opening?.timer !== undefined) return
  const o: Opening = { uses: late ? null : [use], timer: undefined }
  opening = o
  // A window that keeps its connection holds up deleting the database, and that holds up every
  // attempt to open it, without an event.
  o.timer = setTimeout(() => giveUp(o), OPEN_MS)
  const end = (got: IDBDatabase | null) => {
    if (opening !== o) {
      got?.close()
      return
    }
    opening = null
    clearTimeout(o.timer)
    db = got
    if (o.uses) for (const u of o.uses) u(got)
    else if (got) for (const f of files.values()) write(f)
  }
  try {
    const req = indexedDB.open(DB_NAME, 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE)
    req.onsuccess = () => {
      const got = req.result
      // Another window cannot delete the database while this one has it open.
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
    end(null)
  }
}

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
      }
    }
  })
}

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
      () => resolve(value),
    )
  })
}

type Found = { key: Key; draft: Stored }

const readOwn = () =>
  query<Found[] | null>('readonly', (store, found) => {
    const mine = IDBKeyRange.bound([me], [me, []])
    const keys = store.getAllKeys(mine)
    const drafts = store.getAll(mine)
    drafts.onsuccess = () =>
      found(keys.result.map((key, i) => ({ key: key as Key, draft: drafts.result[i] as Stored })))
  }, null)

function keysOf(store: IDBObjectStore, m: MachineId, path: string, use: (keys: Key[]) => void) {
  const req = store.getAllKeys()
  req.onsuccess = () => {
    const wanted = pathKey(m, path)
    use((req.result as Key[]).filter((k) => k[1] === m && pathKey(m, k[2]) === wanted))
  }
}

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

const keyOf = (f: Kept): Key => [me, f.machine, f.path]

function stopTimers(f: Kept): void {
  clearTimeout(f.timer)
  clearTimeout(f.baseTimer)
  f.timer = undefined
  f.baseTimer = undefined
}

function write(f: Kept, was?: () => string): void {
  clearTimeout(f.timer)
  f.timer = undefined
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
    if (f.timer === undefined) write(f)
  }, BASE_MS)
}

function writeWaiting(): void {
  for (const f of files.values()) if (f.timer !== undefined) write(f)
}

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
/** An empty `baseHash` is no sign of it: a file that was deleted has that too. */
const isSettled = (d: Stored) =>
  d.sent === null && Array.isArray(d.changes) && d.changes.length === 0

interface Leaving extends Copied {
  machine: MachineId
  path: string
}
const leaving = new Set<Leaving>()
const leavingOf = (m: MachineId, path: string) =>
  [...leaving].filter((l) => l.machine === m && l.path === path)

async function forgetRecord(key: Key, copied: Copied): Promise<void> {
  const remove = () =>
    transact('readwrite', (store) => {
      store.delete(key)
      // A page going away may not live to see the transaction end by itself.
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
  if (await othersHave(l.machine, l.path)) return
  leaving.delete(l)
  await query<null>('readwrite', (store) => {
    const removeSource = ({ from, fromAt }: Copied) => {
      if (from === undefined) return
      recordOf(store, from, l.machine, l.path, (k, left) => {
        if (left.at !== fromAt) return
        store.delete(k)
        removeSource(left)
      })
    }
    recordOf(store, me, l.machine, l.path, (k, own) => {
      if (isSettled(own)) store.delete(k)
    })
    removeSource(copied)
  }, null)
}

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
    withBase: draft.base !== null,
  }
  files.set(fileKey(m, path), f)
  if (!f.withBase) waitForBase(f)
}

interface Finding {
  machine: MachineId
  path: string
  closed: boolean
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

const moving = new Set<Promise<void>>()

export function retargetDrafts(m: MachineId, from: string, to: string): void {
  const done = moveLeft(m, from, to).finally(() => moving.delete(done))
  moving.add(done)
}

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
            if (isSettled(draft) && words && !isSettled(words)) return
            store.put(draft, target)
          }
        }
      }
    }
  }, null)
}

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
    const done = [...moved, id]
    if (draft.from !== undefined && !done.includes(draft.from)) {
      move(store, draft.from, m, from, to, done)
    }
  })
}

function giveTo(m: MachineId, path: string, from: () => string, to: () => string): void {
  transact('readwrite', (store) => {
    recordOf(store, from(), m, path, (key, draft) => {
      if (isSettled(draft)) return
      store.delete(key)
      store.put(draft, [to(), m, key[2]] satisfies Key)
    })
  })
}

export function handOver(m: MachineId, path: string): void {
  const id = randomId()
  handed.add({ machine: m, path, id })
  const f = files.get(fileKey(m, path))
  if (f) write(f, () => me)
  else giveTo(m, path, () => me, () => id)
}

export function takeBack(m: MachineId, path: string): void {
  const h = handedOf(m, path)
  if (!h) return
  handed.delete(h)
  const f = files.get(fileKey(m, path))
  if (f) write(f, () => h.id)
  else giveTo(m, path, () => h.id, () => me)
}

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

export function writeNow(m: MachineId, path: string): void {
  const f = files.get(fileKey(m, path))
  if (!f) return
  stopTimers(f)
  f.withBase = true
  write(f)
}

export function keepDraft(m: MachineId, path: string, draft: Draft): void {
  if (!on) return
  goesOn(m, path, draft)
  writeNow(m, path)
}

let scope: EffectScope | null = null

let reading: Promise<void> = Promise.resolve()

const isGone = (m: MachineId) =>
  m !== 'local' && machinesState.loaded && !machinesState.order.includes(m)

function forgetMachines(): void {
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
      void forgetRecord(key, draft)
      continue
    }
    const doc = editOf(m, path)
    const waits = doc?.readonly === 'outdated' && beingFound(m, path).length === 0
    if (doc === null || waits) goesOn(m, path, draft)
    restoreEdit(m, path, draft)
  }
}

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

export function startEdits(): Promise<void> {
  on = true
  setDraftHooks(hooks)
  talk ??= openTalk(CHANNEL, heard)
  follow()
  forgetMachines()
  reading = restore()
  return reading
}

export async function draftsSettled(): Promise<void> {
  await query<null>('readonly', () => {}, null)
}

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

export function clearEditDrafts(): void {
  forget()
  try {
    indexedDB.deleteDatabase(DB_NAME)
  } catch {
  }
}

export function resetDrafts(): void {
  forget()
  scope?.stop()
  scope = null
  talk?.close()
  talk = null
  leaving.clear()
  claim = null
  knowing = null
  me = ''
  setDraftHooks(null)
}
