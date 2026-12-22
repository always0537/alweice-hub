// Hub windows of one browser, for the tests of what is kept of unsaved words (PRD-40): each has
// modules of its own, as a page has; the fake core, IndexedDB and the BroadcastChannels are
// shared. Loading a window again is closing it and opening one with its `sessionStorage`.
import { IDBFactory, IDBKeyRange, IDBObjectStore } from 'fake-indexeddb'
import { vi } from 'vitest'
import type { MachineView } from '../src/api'
import type { Draft } from '../src/files/edit/draftHooks'
import type { EditDoc } from '../src/files/edit/edits'
import type { Tab } from '../src/workspace/tabs'
import { lastSocket } from './harness'

export const PATH = '/w/a.txt'
export type Row = Draft & { from?: string; fromAt?: number }

/** Fake timers and an empty IndexedDB; call it before each test, after `useFakeCore()`. */
export function fakeBrowser(): void {
  // IndexedDB goes on by `setImmediate`, which stays real.
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'],
  })
  vi.stubGlobal('indexedDB', new IDBFactory())
  vi.stubGlobal('IDBKeyRange', IDBKeyRange)
  vi.stubGlobal('IDBObjectStore', IDBObjectStore)
}

const { setImmediate } = globalThis as unknown as { setImmediate(fn: () => void): void }

/** Lets every answer on its way arrive, the core's and IndexedDB's, without moving the clock. */
export async function arrive(): Promise<void> {
  for (let i = 0; i < 25; i++) {
    await vi.advanceTimersByTimeAsync(0)
    await new Promise<void>((resolve) => setImmediate(resolve))
  }
}
export async function wait(ms: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms)
  await arrive()
}

/** What is kept, by `window machine path`; empty when there is no database. */
export async function kept(): Promise<Map<string, Row>> {
  if (!(await databases()).includes('alweice-edits')) return new Map()
  const db = await new Promise<IDBDatabase>((resolve) => {
    const req = indexedDB.open('alweice-edits', 1)
    req.onsuccess = () => resolve(req.result)
  })
  const store = db.transaction('drafts').objectStore('drafts')
  const all = <T>(req: IDBRequest<T>) =>
    new Promise<T>((resolve) => (req.onsuccess = () => resolve(req.result)))
  const [keys, rows] = await Promise.all([all(store.getAllKeys()), all(store.getAll())])
  db.close()
  return new Map(keys.map((k, i) => [(k as string[]).join(' '), rows[i] as Row]))
}
export const databases = async () => (await indexedDB.databases()).map((d) => d.name)

/** Puts a record there as another window would have. */
export async function keep(key: [string, string, string], row: Row): Promise<void> {
  const db = await new Promise<IDBDatabase>((resolve) => {
    const req = indexedDB.open('alweice-edits', 1)
    req.onupgradeneeded = () => req.result.createObjectStore('drafts')
    req.onsuccess = () => resolve(req.result)
  })
  const tx = db.transaction('drafts', 'readwrite')
  tx.objectStore('drafts').put(row, key)
  await new Promise<void>((resolve) => (tx.oncomplete = () => resolve()))
  db.close()
}

const open = new Set<Page>()

type Page = Awaited<ReturnType<typeof load>>
export type Win = Page & {
  /** A window that starts with this one's `sessionStorage`; this one stays. */
  duplicate(...paths: string[]): Promise<Win>
  reload(...paths: string[]): Promise<Win>
}

/** A window with file tabs for `paths` (`machine path`, or a path of this one), signed in. */
export async function openWindow(...paths: string[]): Promise<Win> {
  sessionStorage.clear()
  return windowOf(await load(paths))
}

function windowOf(page: Page): Win {
  const duplicate = async (...paths: string[]) => {
    sessionStorage.clear()
    for (const [k, v] of Object.entries(page.storage())) sessionStorage.setItem(k, v)
    return windowOf(await load(paths))
  }
  const reload = (...paths: string[]) => {
    page.close()
    return duplicate(...paths)
  }
  return { ...page, duplicate, reload }
}

async function load(paths: string[]) {
  vi.resetModules()
  const drafts = await import('../src/files/edit/drafts')
  const hooks = await import('../src/files/edit/draftHooks')
  const edits = await import('../src/files/edit/edits')
  const { insertTab, retargetFiles, tabKey, tabs, takeTab } = await import('../src/workspace/tabs')
  const { session } = await import('../src/session')
  const { lockState } = await import('../src/lock')
  const { machinesState } = await import('../src/machines')
  const { watchSignIn } = await import('../src/sessions')
  const events = await import('../src/events')
  const { resetWatches } = await import('../src/files/watch')

  session.phase = 'ready'
  session.signedIn = true
  events.startEvents(0, 'R0')
  const socket = lastSocket()
  socket.serverOpen()
  const say = (type: string, seq: number, data: unknown) =>
    socket.serverSend({ machine: 'local', seq, type, session: null, data })
  say('hello', 0, { run: 'R0' })
  let seq = 0

  const setTabs = (list: string[]) => {
    const next = list.map((p): Tab => {
      const [machine, path] = p.includes(' ') ? p.split(' ') : ['local', p]
      return { kind: 'file', machine: machine!, path: path! }
    })
    const keys = next.map(tabKey)
    for (const t of tabs.value) if (!keys.includes(tabKey(t))) takeTab(tabKey(t))
    for (const t of next) insertTab(t, null)
  }
  setTabs(paths)
  let storage: Record<string, string> = {}

  const w = {
    ...drafts,
    ...hooks,
    ...edits,
    session,
    lockState,
    machinesState,
    watchSignIn,
    retargetFiles,
    setTabs,
    storage: () => storage,
    /** `startEdits`, and what it asks the other windows for `ms`, until everything is settled. */
    async start(ms = 200) {
      const started = drafts.startEdits()
      storage = { ...sessionStorage }
      await wait(ms)
      await started
      storage = { ...sessionStorage }
      await arrive()
    },
    async opened(path = PATH, m = 'local'): Promise<EditDoc> {
      const doc = edits.openEdit(m, path)
      await arrive()
      return doc
    },
    machine(list: MachineView[]) {
      machinesState.list = list
      machinesState.order = ['local', ...list.map((x) => x.id)]
      machinesState.loaded = true
    },
    /** The watch hears that the file changed. */
    async heard(path = PATH) {
      say('files.changed', ++seq, { paths: [path] })
      await arrive()
    },
    /** Its page is gone, without a word: what waits to be written is not. */
    close() {
      open.delete(w)
      drafts.resetDrafts()
      edits.resetEdits()
      resetWatches()
      events.stopEvents()
    },
  }
  open.add(w)
  return w
}

/** Call it after each test. */
export function closeWindows(): void {
  for (const w of [...open]) w.close()
  vi.useRealTimers()
}
