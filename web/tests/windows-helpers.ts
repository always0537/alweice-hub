// Hub windows of one browser, for the tests of what windows know of each other (PRD-42): each has
// modules, a name, a `sessionStorage`, an `opener` and events of its own, as a page has;
// `localStorage` and the BroadcastChannels are shared. Which window's these are at any moment
// goes by whose code runs (`AsyncLocalStorage`), also after a timer or an `await`.
import { vi } from 'vitest'
import { effectScope, watch } from 'vue'
import { createMemoryHistory } from 'vue-router'
import { FakeBroadcastChannel, sessionOf } from './harness'
import type { Layout, PartBox } from '../src/workspace/parts'
import type { Tab } from '../src/workspace/tabs'

// This project has no Node types, hence the cast.
interface Hooks {
  AsyncLocalStorage: new () => { run<T>(at: Ctx, fn: () => T): T; getStore(): Ctx | undefined }
  AsyncResource: { bind<F>(fn: F): F }
}
const { AsyncLocalStorage, AsyncResource } = (await import(
  'node:async_hooks' as string
)) as Hooks
const context = new AsyncLocalStorage()

class FakeStorage {
  readonly map = new Map<string, string>()
  /** As one that is full, or not allowed. */
  refuses = false
  constructor(readonly changed: (key: string) => void = () => {}) {}
  private use() {
    if (this.refuses) throw new DOMException('no', 'SecurityError')
    return this.map
  }
  get length() {
    return this.use().size
  }
  key(i: number) {
    return [...this.use().keys()][i] ?? null
  }
  getItem(key: string) {
    return this.use().get(key) ?? null
  }
  setItem(key: string, value: string) {
    this.use().set(key, value)
    this.changed(key)
  }
  removeItem(key: string) {
    if (this.use().delete(key)) this.changed(key)
  }
}

/** What another window sees of one. */
export interface Ref {
  closed: boolean
  name: string
  location: { href: string; replace?: (url: string) => void }
  __hubMain?: unknown
  close(): void
  focus?: () => void
}

interface Ctx {
  name: string
  storage: FakeStorage
  events: EventTarget
  opener: Ref | null
  hubMain: unknown
  /** `window.close()`; it closes only where `closable`. */
  close: ReturnType<typeof vi.fn>
  /** `window.open()`: a window by its name, else a new blank one, unless a test says otherwise. */
  open: ReturnType<typeof vi.fn>
  bounds: { screenX: number; screenY: number; innerWidth: number; innerHeight: number }
  ref: Ref
}

/** Shared by all windows; a write is an event in every other one. */
export let shared: FakeStorage
let all: Ctx[] = []
let pages: { stop(): void }[] = []
export let blanks: Ref[] = []

const PAGE_EVENTS = ['pagehide', 'pageshow', 'resize', 'blur', 'storage']
const original = new Map<string, PropertyDescriptor | undefined>()

function define(key: string, d: PropertyDescriptor) {
  if (!original.has(key)) original.set(key, Object.getOwnPropertyDescriptor(globalThis, key))
  Object.defineProperty(globalThis, key, { configurable: true, ...d })
}
const inCtx = (key: string, get: (c: Ctx) => unknown, set?: (c: Ctx, v: never) => void) => {
  const before = (globalThis as Record<string, unknown>)[key]
  define(key, {
    get: () => {
      const c = context.getStore()
      return c ? get(c) : before
    },
    set: (v: never) => {
      const c = context.getStore()
      if (c) set?.(c, v)
    },
  })
}

/** Fake timers and an empty browser; call it before each test, after `useFakeCore()`. */
export function fakeWindows(): void {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'],
  })
  for (const key of ['setTimeout', 'setInterval'] as const) {
    const fake = globalThis[key] as (fn: () => void, ms?: number) => unknown
    vi.stubGlobal(key, (fn: () => void, ms?: number) => fake(AsyncResource.bind(fn), ms))
  }
  const Channel = function (name: string) {
    return new Proxy(new FakeBroadcastChannel(name), {
      set: (t, key, v) => Reflect.set(t, key, key === 'onmessage' ? AsyncResource.bind(v) : v),
      get: (t, key) => {
        const v = Reflect.get(t, key) as unknown
        return key !== 'onmessage' && typeof v === 'function' ? v.bind(t) : v
      },
    })
  }
  vi.stubGlobal('BroadcastChannel', Channel)
  all = []
  pages = []
  blanks = []
  shared = new FakeStorage((key) => {
    const from = context.getStore()
    for (const c of all) {
      if (c !== from && !c.ref.closed) fire(c, new StorageEvent('storage', { key }))
    }
  })
  define('localStorage', { value: shared, writable: true })
  inCtx('sessionStorage', (c) => c.storage)
  inCtx('name', (c) => c.name, (c, v) => (c.name = v))
  inCtx('opener', (c) => c.opener)
  inCtx('close', (c) => c.close)
  inCtx('open', (c) => c.open)
  inCtx('__hubMain', (c) => c.hubMain, (c, v) => (c.hubMain = v))
  for (const key of ['screenX', 'screenY', 'innerWidth', 'innerHeight'] as const) {
    inCtx(key, (c) => c.bounds[key])
  }
  for (const key of ['addEventListener', 'removeEventListener'] as const) {
    const real = globalThis[key].bind(globalThis) as (...args: unknown[]) => void
    define(key, {
      value: (type: string, fn: () => void, opts?: unknown) => {
        const c = context.getStore()
        if (c && PAGE_EVENTS.includes(type)) c.events[key](type, fn)
        else real(type, fn, opts)
      },
      writable: true,
    })
  }
}

const fire = (c: Ctx, e: Event) => context.run(c, () => void c.events.dispatchEvent(e))

/** Call it after each test. */
export function forgetWindows(): void {
  for (const p of pages) p.stop()
  for (const [key, d] of original) {
    if (d) Object.defineProperty(globalThis, key, d)
    else delete (globalThis as Record<string, unknown>)[key]
  }
  original.clear()
  vi.useRealTimers()
}

// Not one of the fake timers: the body of an answer is read by it.
const { setImmediate } = globalThis as unknown as { setImmediate(fn: () => void): void }

/** Lets what is under way arrive without moving the clock. */
export async function arrive(): Promise<void> {
  for (let i = 0; i < 10; i++) {
    await vi.advanceTimersByTimeAsync(0)
    await new Promise<void>((resolve) => setImmediate(resolve))
  }
}
export async function wait(ms: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms)
  await arrive()
}

export interface Opening {
  name?: string
  /** What the browser copies into a window opened from another, or a duplicated one. */
  storage?: Record<string, string>
  opener?: Ref | null
  path?: string
  /** Whether `window.close()` closes it. */
  closable?: boolean
  signedIn?: boolean
  locked?: boolean
  /** Gives and takes tabs, with what is unsaved of files; `fakeBrowser()` is needed. */
  moves?: boolean
  /** Goes to the window that has a tab asked for; `moves` is needed. */
  finds?: boolean
  /** Called before anything the page asked is answered. */
  setup?: (tabs: typeof import('../src/workspace/tabs')) => void
}

function makeCtx({ name = '', storage = {}, opener = null, closable = true }: Opening): Ctx {
  const c: Ctx = {
    name,
    storage: new FakeStorage(),
    events: new EventTarget(),
    opener,
    hubMain: undefined,
    close: vi.fn(() => {
      if (!closable) return
      c.ref.closed = true
      fire(c, new Event('pagehide'))
    }),
    open: vi.fn((_url: string, wanted: string) => {
      const found = all.find((x) => x.name === wanted && !x.ref.closed)
      if (found) return found.ref
      const before = blanks.find((b) => b.name === wanted && !b.closed)
      if (before) return before
      const blank: Ref = {
        closed: false,
        name: wanted,
        location: { href: 'about:blank', replace: vi.fn() },
        close: vi.fn(() => void (blank.closed = true)),
        focus: vi.fn(),
      }
      blanks.push(blank)
      return blank
    }),
    bounds: { screenX: 10, screenY: 20, innerWidth: 1280, innerHeight: 720 },
    ref: {
      closed: false,
      get name() {
        return c.name
      },
      location: { href: 'http://hub/' },
      // A page sees itself as `window`; the others see its ref.
      get __hubMain() {
        return c.hubMain === globalThis ? c.ref : c.hubMain
      },
      close: () => {},
      focus: vi.fn(),
    },
  }
  for (const [k, v] of Object.entries(storage)) c.storage.setItem(k, v)
  return c
}

type Page = Awaited<ReturnType<typeof load>>
export type Win = Page & {
  /** The same window loads the page again, `ms` later. */
  reload(opening?: Opening, settle?: boolean, ms?: number): Promise<Win>
}

/** A new window, once it runs; `settle` waits also for what it asks the others. */
export async function openWindow(opening: Opening = {}, settle = true): Promise<Win> {
  const c = makeCtx(opening)
  all.push(c)
  return windowOf(c, opening, settle)
}

async function windowOf(c: Ctx, opening: Opening, settle: boolean): Promise<Win> {
  const page = await load(c, opening)
  if (settle) await wait(200)
  // Not a copy: what the page shows is read as it is by then.
  return Object.assign(page, {
    async reload(opening: Opening = {}, settle = true, ms = 0) {
      await page.fire('pagehide')
      page.stop()
      if (ms > 0) await wait(ms)
      const path = page.router.currentRoute.value.fullPath
      return windowOf(c, { path, ...opening }, settle)
    },
  })
}

async function load(c: Ctx, { path = '/', signedIn = true, locked = false, moves: moving = false, finds = false, setup }: Opening) {
  vi.resetModules()
  const run = <T>(fn: () => T): T => context.run(c, fn)
  return run(async () => {
    const identity = await import('../src/windows/me')
    const finding = await import('../src/windows/find')
    const life = await import('../src/windows/life')
    const messages = await import('../src/windows/messages')
    const moves = await import('../src/windows/move')
    const opening = await import('../src/windows/open')
    const records = await import('../src/windows/records')
    const restore = await import('../src/windows/restore')
    const screens = await import('../src/windows/screens')
    const tabs = await import('../src/workspace/tabs')
    const machines = await import('../src/machines')
    const api = await import('../src/api')
    const events = await import('../src/events')
    const drafts = await import('../src/files/edit/drafts')
    const edits = await import('../src/files/edit/edits')
    const files = await import('../src/files/fileTabs')
    const { session } = await import('../src/session')
    const { lockState } = await import('../src/lock')
    const { makeRouter } = await import('../src/router')
    session.phase = 'ready'
    session.signedIn = signedIn
    lockState.locked = locked
    const scope = effectScope()
    const router = makeRouter(createMemoryHistory())
    await router.push(path)

    let stopped = false
    // As main.ts does.
    void identity.decideMe(router.currentRoute.value.path).then(() => {
      if (stopped) return
      if (finds) void finding.startFind()
      scope.run(() => tabs.startTabs(router))
      setup?.(tabs)
      if (moving) void drafts.startEdits()
      void records.startRecords()
      void life.startLife()
      if (moving) void moves.startMoves()
      void screens.startScreens()
      void restore.startRestore()
      // As App does.
      scope.run(() => watch(life.ready, (is) => is && void restore.reopenWindows()))
    })
    await arrive()

    const stop = () => {
      stopped = true
      pages.splice(pages.indexOf(page), 1)
      c.events = new EventTarget()
      scope.stop()
      messages.stopMessages()
      records.stopRecords()
      life.stopLife()
      moves.stopMoves()
      screens.stopScreens()
      restore.stopRestore()
      finding.stopFind()
      edits.resetEdits()
      events.stopEvents()
      drafts.resetDrafts()
    }
    const page = { stop }
    pages.push(page)
    const inPart = (box: Layout['root']): PartBox[] =>
      box.kind === 'part' ? [box] : box.items.flatMap(inPart)
    const go = async (fn: () => void) => {
      run(fn)
      await arrive()
    }
    return {
      ...identity,
      blockedWindows: restore.blockedWindows,
      ...messages,
      ...records,
      ...life,
      ...opening,
      ...moves,
      ...finding,
      ...edits,
      fileTabEntry: files.fileTabEntry,
      lockState,
      listSessions: api.listSessions,
      startEvents: events.startEvents,
      machinesState: machines.machinesState,
      ...tabs,
      startEdits: drafts.startEdits,
      ctx: c,
      ref: c.ref,
      session,
      router,
      run,
      get name() {
        return c.name
      },
      get storage() {
        return Object.fromEntries(c.storage.map)
      },
      /** `<group>.<id>` */
      get self() {
        return `${identity.me.value!.group}.${identity.me.value!.id}`
      },
      /** Its record, as it is kept. */
      get record() {
        const { group, id } = identity.me.value!
        return JSON.parse(shared.getItem(`alweice-hub-win.${group}.${id}`) ?? 'null')
      },
      /** The ids and paths of its tabs. */
      get shown() {
        return inPart(tabs.layout.value.root).flatMap((p) =>
          p.tabs.map((t) => (t.kind === 'file' ? t.path : t.id)),
        )
      },
      go,
      stop,
      fire: (type: string, more: object = {}) =>
        go(() => c.events.dispatchEvent(Object.assign(new Event(type), more))),
      /** Its page goes, as when the window is closed or loads another. */
      async close() {
        c.ref.closed = true
        await go(() => c.events.dispatchEvent(new Event('pagehide')))
        stop()
      },
    }
  })
}

export const conversation = (id: string): Tab => ({ kind: 'session', machine: 'local', id })
export const file = (path: string, machine = 'local'): Tab => ({ kind: 'file', machine, path })
export const listed = (...ids: string[]) => ids.map((id) => sessionOf(id))
