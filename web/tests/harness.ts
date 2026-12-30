// What every web test shares: a fake `fetch` that answers from a queue per `METHOD /path` and
// records each call, a fake `WebSocket` the test drives, and mounting the app on a memory router.
// `calls`, `sockets`, `wrapper` and `router` are live bindings: importers always see the
// current ones. Importing it also installs stand-ins for the browser APIs jsdom lacks (below),
// which tests that mount a single component need too.
import { afterEach, beforeEach, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, type Router } from 'vue-router'
import App from '../src/App.vue'
import { makeRouter } from '../src/router'
import { API_VERSION, type AuthState, type CommandSpec, type DeviceInfo, type Session } from '../src/api'
import { resetConversationCache } from '../src/conversations'
import { resetServices } from '../src/services'
import { resetSession } from '../src/session'
import { stopWaiting } from '../src/localUpdate'
import { resetLock } from '../src/lock'
import { resetNotifications } from '../src/notifications'
import { resetSessions } from '../src/sessions'
import { resetSignIns } from '../src/signIns'
import { resetDrafts } from '../src/files/edit/drafts'
import { resetEdits } from '../src/files/edit/edits'
import { resetTransfers } from '../src/files/transfers'
import { clearPromptDrafts } from '../src/promptDrafts'
import { resetPrompts } from '../src/prompts'
import { hideToast } from '../src/toast'
import { closeDialog, setDrawer, setRightDrawer, type SettingsSection } from '../src/ui'

// jsdom 31 has no <dialog>.showModal/close, no Popover API, no scrollIntoView, and never matches
// :focus-visible. Minimal stand-ins, installed only where missing; components keep their own
// open state instead of reading :popover-open (always false here).
const dialogProto = HTMLDialogElement.prototype as Partial<HTMLDialogElement>
if (typeof dialogProto.showModal !== 'function') {
  dialogProto.showModal = function (this: HTMLDialogElement) {
    this.setAttribute('open', '')
  }
}
if (typeof dialogProto.close !== 'function') {
  dialogProto.close = function (this: HTMLDialogElement) {
    if (!this.hasAttribute('open')) return
    this.removeAttribute('open')
    this.dispatchEvent(new Event('close'))
  }
}
const elementProto = HTMLElement.prototype as Partial<HTMLElement>
// jsdom treats every element with a popover attribute as a closed popover (it can't be
// focused), so a shown one sets the attribute aside until it is hidden again.
if (typeof elementProto.showPopover !== 'function') {
  elementProto.showPopover = function (this: HTMLElement) {
    if (!this.hasAttribute('popover')) return
    this.dataset.shownPopover = this.getAttribute('popover')!
    this.removeAttribute('popover')
  }
  elementProto.hidePopover = function (this: HTMLElement) {
    const kind = this.dataset.shownPopover
    if (kind === undefined) return
    delete this.dataset.shownPopover
    this.setAttribute('popover', kind)
  }
  elementProto.togglePopover = function (this: HTMLElement) {
    const shown = this.dataset.shownPopover !== undefined
    if (shown) this.hidePopover()
    else this.showPopover()
    return !shown
  }
}
if (typeof Element.prototype.scrollIntoView !== 'function') {
  Element.prototype.scrollIntoView = function () {}
}
// jsdom has no layout: scrolling does nothing (where it goes is tested in e2e).
if (typeof Element.prototype.scrollTo !== 'function') {
  Element.prototype.scrollTo = function () {} as typeof Element.prototype.scrollTo
}
// Nor do parts of a text have a place, which CodeMirror asks for.
if (typeof Range.prototype.getClientRects !== 'function') {
  Range.prototype.getClientRects = () => [] as unknown as DOMRectList
  Range.prototype.getBoundingClientRect = () => new DOMRect()
}
// CodeMirror takes jsdom for Safari, where it finds the selection in a shadow root with this.
if (typeof document.execCommand !== 'function') document.execCommand = () => false
// Nor ResizeObserver: one that never reports (heights are e2e's).
if (typeof window.ResizeObserver !== 'function') {
  window.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver
}
// Nor IntersectionObserver: one that reports nothing until a test calls intersect, so a test
// that does not care never checks a path on screen (and asks the fake core nothing more).
export class FakeIntersectionObserver {
  static all: FakeIntersectionObserver[] = []
  readonly targets = new Set<Element>()
  constructor(readonly callback: IntersectionObserverCallback) {
    FakeIntersectionObserver.all.push(this)
  }
  observe(el: Element) {
    this.targets.add(el)
  }
  unobserve(el: Element) {
    this.targets.delete(el)
  }
  disconnect() {
    this.targets.clear()
  }
  takeRecords() {
    return []
  }
}
if (typeof window.IntersectionObserver !== 'function') {
  window.IntersectionObserver = FakeIntersectionObserver as unknown as typeof IntersectionObserver
}
function report(isIntersecting: boolean, el?: Element) {
  for (const o of [...FakeIntersectionObserver.all]) {
    const shown = [...o.targets].filter((t) => el === undefined || t === el)
    if (shown.length === 0) continue
    const entries = shown.map((target) => ({ target, isIntersecting }))
    o.callback(entries as unknown as IntersectionObserverEntry[], o as unknown as IntersectionObserver)
  }
}
/** Reports every observed element (or only `el`) as on screen. */
export function intersect(el?: Element): void {
  report(true, el)
}
/** Reports every observed element (or only `el`) as off screen. */
export function leave(el?: Element): void {
  report(false, el)
}
export function intersectAll(): void {
  intersect()
}
// Nor media queries: matchMedia answers for a screen `screenWidth` px wide (a desktop unless a
// test calls setScreenWidth) that does not ask for reduced motion, used with a mouse unless a
// test calls setTouchPrimary.
let screenWidth = 1280
/** Makes matchMedia answer for a screen this wide; useFakeCore sets it back to a desktop. */
export function setScreenWidth(px: number) {
  screenWidth = px
}
const TOUCH_QUERY = '(hover: none) and (pointer: coarse)'
let touch = false
/** Makes matchMedia answer `on` for a touch-first device; useFakeCore sets it back to false. */
export function setTouchPrimary(on: boolean) {
  touch = on
}
if (typeof window.matchMedia !== 'function') {
  window.matchMedia = (query: string) => {
    const min = /\(min-width:\s*(\d+)px\)/.exec(query)
    const max = /\(max-width:\s*(\d+)px\)/.exec(query)
    const matches =
      query.trim().replace(/\s+/g, ' ') === TOUCH_QUERY
        ? touch
        : min
          ? screenWidth >= Number(min[1])
          : max
            ? screenWidth <= Number(max[1])
            : false
    return {
      matches,
      media: query,
      onchange: null,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
      dispatchEvent: () => false,
    } as MediaQueryList
  }
}
// Every focus here comes from a test, which plays the keyboard: the focused element matches.
const matches = Element.prototype.matches
Element.prototype.matches = function (this: Element, selector: string) {
  if (selector === ':focus-visible') return this === document.activeElement
  return matches.call(this, selector)
} as typeof matches

/**
 * `raw`: the body's bytes as they are, instead of `body` as JSON; a stream that errors stands for
 * a connection cut while the body is read.
 */
type Answered = {
  status: number
  body?: unknown
  raw?: Uint8Array | ReadableStream<Uint8Array>
  headers?: Record<string, string>
}
/** `redirect`: what fetch gives for a redirect it does not follow (`redirect: 'manual'`). */
export type Reply = Answered | 'network-error' | 'pending' | 'redirect' | { later: Promise<Answered> }
export type Call = { method: string; path: string; headers: Record<string, string>; body?: string }

export let calls: Call[] = []
let replies: Record<string, Reply[]> = {}

/** Queues answers for `METHOD /path`; the last one repeats. */
export function answer(key: string, ...r: Reply[]) {
  replies[key] = r
}

/** The device `GET /api/auth/state` describes when signed in, unless a test says otherwise. */
export const DEVICE: DeviceInfo = {
  id: 'D1',
  name: 'Chrome on Windows',
  passkey: false,
  passkeyAvailable: 'yes',
  passkeySetupFree: false,
}

/**
 * `GET /api/auth/state`'s answer: not locked when signed in, locking after 300 seconds, on
 * `DEVICE`; `over` changes any field.
 */
export const state = (
  passwordSet: boolean,
  signedIn: boolean,
  api = API_VERSION,
  over: Partial<AuthState> = {},
) => ({
  status: 200,
  body: {
    api,
    passwordSet,
    signedIn,
    locked: signedIn ? false : null,
    lockAfterSecs: 300,
    device: signedIn ? DEVICE : null,
    ...over,
  },
})
export const error = (status: number, code: string, message: string) => ({
  status,
  body: { error: { code, message } },
})

export function fakeFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const method = init.method ?? 'GET'
  calls.push({
    method,
    path,
    headers: (init.headers ?? {}) as Record<string, string>,
    body: init.body as string | undefined,
  })
  const queue = replies[`${method} ${path}`] ?? []
  let reply = queue.length > 1 ? queue.shift()! : queue[0]
  // The usage panel asks for the e-mail of every agent of every machine: none, unless a test says.
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/agents\/[^/]+\/account$/.test(path)
  ) {
    reply = { status: 200, body: { email: null } }
  }
  // New conversation asks for the recent folders of every agent it picks (PRD-36): none, unless
  // a test says.
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+\/api)?\/api\/agents\/[^/]+\/recent-folders$/.test(path)
  ) {
    reply = { status: 200, body: { folders: [] } }
  }
  // The files panel follows the paste jobs of its machine (PRD-38): none, unless a test says.
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/files\/jobs$/.test(path)
  ) {
    reply = { status: 200, body: { jobs: [] } }
  }
  // The folders made root (PRD-43), read by Places and told by what makes one root: none kept,
  // unless a test says.
  if (reply === undefined && /^(\/api\/machines\/[^/]+)?\/api\/files\/roots$/.test(path)) {
    if (method === 'GET') reply = { status: 200, body: { folders: [] } }
    if (method === 'POST') reply = { status: 204 }
  }
  // The transfers between machines (PRD-39), read by whatever shows or counts them: none, unless
  // a test says.
  if (reply === undefined && method === 'GET' && path === '/api/transfers') {
    reply = { status: 200, body: { transfers: [] } }
  }
  // Agent settings asks for the sign-ins of its machine (PRD-45): none, unless a test says.
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/agents\/sign-ins$/.test(path)
  ) {
    reply = { status: 200, body: { run: 'R', signIns: [] } }
  }
  // The plugins dialog asks for a check of the marketplaces when it opens (PRD-55): taken, unless
  // a test says.
  if (
    reply === undefined &&
    method === 'POST' &&
    /^(\/api\/machines\/[^/]+)?\/api\/plugins\/check$/.test(path)
  ) {
    reply = { status: 202 }
  }
  // The page of system prompts (PRD-65): no agent, unless a test says.
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/agents\/prompts$/.test(path)
  ) {
    reply = { status: 200, body: { prompts: [] } }
  }
  // The page of variables (PRD-68): none, and no agent, unless a test says.
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/variables$/.test(path)
  ) {
    reply = { status: 200, body: { variables: [], agents: [] } }
  }
  // The machines dialog has the core look for a new release (PRD-61): done, unless a test says.
  if (reply === undefined && method === 'POST' && path === '/api/update/check') {
    reply = { status: 204 }
  }
  // Settings reads the services as it opens, and its Services page has the core ask them for their
  // tools (PRD-72): none, unless a test says.
  if (reply === undefined && method === 'GET' && path === '/api/services') {
    reply = { status: 200, body: { services: [] } }
  }
  if (reply === undefined && method === 'POST' && path === '/api/services/refresh') {
    reply = { status: 202, body: {} }
  }
  // That page also reads the agents and projects of its machine: none, unless a test says.
  if (reply === undefined && method === 'GET' && path === '/api/plugins/hub') {
    const list = { git: true, agents: [], marketplaces: [], plugins: [], projects: [], jobs: [] }
    reply = { status: 200, body: list }
  }
  if (reply === undefined) throw new Error(`no answer for ${method} ${path}`)
  if (reply === 'network-error') return Promise.reject(new TypeError('Failed to fetch'))
  if (reply === 'redirect') {
    return Promise.resolve({ type: 'opaqueredirect', ok: false, status: 0 } as Response)
  }
  // Never settles, also not when the request is aborted.
  if (reply === 'pending') return new Promise(() => {})
  if ('later' in reply) return reply.later.then(respond)
  return Promise.resolve(respond(reply))
}

function respond(reply: Answered): Response {
  const body =
    reply.raw !== undefined
      ? reply.raw
      : reply.body === undefined
        ? null
        : JSON.stringify(reply.body)
  return new Response(body as BodyInit | null, { status: reply.status, headers: reply.headers })
}

/** An answer the test gives when it chooses: `reply` to queue, `give` to answer. */
export function later(): { reply: Reply; give: (r: Answered) => void } {
  let give!: (r: Answered) => void
  const promise = new Promise<Answered>((resolve) => (give = resolve))
  return { reply: { later: promise }, give }
}

/**
 * A WebSocket the test plays the server of: `serverOpen`, `serverSend` and `serverClose` make
 * the app see the connection open, a message arrive and the connection close.
 */
export class FakeWebSocket {
  static readonly CONNECTING = 0
  static readonly OPEN = 1
  static readonly CLOSING = 2
  static readonly CLOSED = 3

  readyState = FakeWebSocket.CONNECTING
  /** The code the app closed it with, once it did. */
  closedWith: number | null = null
  onopen: ((e: Event) => void) | null = null
  onmessage: ((e: { data: string }) => void) | null = null
  onclose: ((e: { code: number }) => void) | null = null
  onerror: ((e: Event) => void) | null = null

  constructor(readonly url: string) {
    sockets.push(this)
  }

  /** The app closing it: no `close` event, as the app does not wait for one. */
  close(code = 1000) {
    this.closedWith = code
    this.readyState = FakeWebSocket.CLOSED
  }

  send() {
    throw new Error('the app sends nothing over /api/events')
  }

  serverOpen() {
    this.readyState = FakeWebSocket.OPEN
    this.onopen?.(new Event('open'))
  }

  serverSend(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) })
  }

  serverClose(code = 1006) {
    this.readyState = FakeWebSocket.CLOSED
    this.onclose?.({ code })
  }
}

/**
 * A BroadcastChannel within this test: a message posted on one goes, at once and as a copy, to
 * every other open one of the same name (other tabs, as a test plays them). Closed ones neither
 * send nor receive. useFakeCore installs it and forgets every channel before each test.
 */
export class FakeBroadcastChannel {
  static open: FakeBroadcastChannel[] = []
  onmessage: ((e: MessageEvent) => void) | null = null
  private listeners = new Set<(e: MessageEvent) => void>()
  private closed = false

  constructor(readonly name: string) {
    FakeBroadcastChannel.open.push(this)
  }

  postMessage(data: unknown) {
    if (this.closed) throw new Error('the channel is closed')
    const copy = JSON.stringify(data)
    for (const other of [...FakeBroadcastChannel.open]) {
      if (other === this || other.name !== this.name || other.closed) continue
      const e = new MessageEvent('message', { data: JSON.parse(copy) })
      other.onmessage?.(e)
      for (const listener of [...other.listeners]) listener(e)
    }
  }

  addEventListener(type: string, listener: (e: MessageEvent) => void) {
    if (type === 'message') this.listeners.add(listener)
  }

  removeEventListener(type: string, listener: (e: MessageEvent) => void) {
    if (type === 'message') this.listeners.delete(listener)
  }

  close() {
    this.closed = true
    FakeBroadcastChannel.open = FakeBroadcastChannel.open.filter((c) => c !== this)
  }
}

/**
 * An XMLHttpRequest the test plays the server of (jsdom's never sends): it keeps what the app
 * asked for, and `progress`, `respond`, `fail` make the app see the upload go on, an answer and
 * the connection fail. `abort` fires `abort`, as a browser does. Tests install it themselves
 * (`vi.stubGlobal('XMLHttpRequest', FakeXhr)`).
 */
export class FakeXhr {
  /** Every one the app made, oldest first. */
  static all: FakeXhr[] = []
  static last(): FakeXhr {
    const x = FakeXhr.all.at(-1)
    if (!x) throw new Error('no XMLHttpRequest was made')
    return x
  }

  method = ''
  url = ''
  headers: Record<string, string> = {}
  body: unknown = undefined
  sent = false
  aborted = false
  status = 0
  statusText = ''
  responseText = ''
  timeout = 0
  onload: (() => void) | null = null
  onerror: (() => void) | null = null
  ontimeout: (() => void) | null = null
  onabort: (() => void) | null = null
  readonly upload: { onprogress: ((e: { loaded: number; total: number }) => void) | null } = {
    onprogress: null,
  }

  constructor() {
    FakeXhr.all.push(this)
  }

  open(method: string, url: string) {
    this.method = method
    this.url = url
  }

  setRequestHeader(name: string, value: string) {
    this.headers[name] = value
  }

  send(body?: unknown) {
    this.sent = true
    this.body = body
  }

  abort() {
    this.aborted = true
    this.onabort?.()
  }

  progress(loaded: number, total = loaded) {
    this.upload.onprogress?.({ loaded, total })
  }

  respond(status: number, body?: unknown, statusText = '') {
    this.status = status
    this.statusText = statusText
    this.responseText = body === undefined ? '' : JSON.stringify(body)
    this.onload?.()
  }

  fail() {
    this.onerror?.()
  }
}

/** Every socket the app opened, oldest first. */
export let sockets: FakeWebSocket[] = []
/** The socket the app opened last. */
export const lastSocket = () => {
  const s = sockets.at(-1)
  if (!s) throw new Error('no WebSocket was opened')
  return s
}

export let wrapper: VueWrapper
export let router: Router

export async function open(path: string) {
  // Mounting the app again stands for loading the page again, which starts with an empty
  // conversation cache: the cache lives only in the tab's memory (PRD-14).
  resetConversationCache()
  router = makeRouter(createMemoryHistory())
  // Done before mounting: otherwise the router's own first navigation (to /) can win.
  await router.push(path)
  wrapper = mount(App, { global: { plugins: [router] }, attachTo: document.body })
  await settle()
}

/** As `open`, but the app starts before the address is resolved, as in a browser. */
export async function load(path: string) {
  resetConversationCache()
  const history = createMemoryHistory()
  history.replace(path)
  router = makeRouter(history)
  wrapper = mount(App, { global: { plugins: [router] }, attachTo: document.body })
  await settle()
}

export async function settle() {
  for (let i = 0; i < 5; i++) {
    await flushPromises()
    await router.isReady()
  }
}

export async function openSection(section: SettingsSection) {
  // Focused first, as a click does in a browser: where focus goes back to.
  const button = wrapper.get('[data-test=settings]')
  ;(button.element as HTMLElement).focus()
  await button.trigger('click')
  await wrapper.get(`[data-test=settings-nav-${section}]`).trigger('click')
  await settle()
}

export async function signOut() {
  await openSection('thisDevice')
  await wrapper.get('[data-test=sign-out]').trigger('click')
  await settle()
}

export async function signIn(password: string) {
  await wrapper.find('input[type=password]').setValue(password)
  await wrapper.find('form').trigger('submit')
  await settle()
}

/**
 * Opens every folded group of tool calls in the conversation shown, so that every item is on the
 * page (consecutive tool calls fold into a group, PRD-11).
 */
export async function unfold() {
  for (;;) {
    const folded = wrapper.find('[data-test=group-summary][aria-expanded=false]')
    if (!folded.exists()) return
    await folded.trigger('click')
    await settle()
  }
}

/** The first button whose text is `text`. */
export function button(text: string) {
  const found = wrapper.findAll('button').find((b) => b.text() === text)
  if (!found) throw new Error(`no button "${text}"`)
  return found
}

export const KINDS = {
  kinds: [
    { kind: 'claude', kindName: 'Claude Code', customDir: true },
    { kind: 'agy', kindName: 'Antigravity CLI', customDir: false },
  ],
}

/** The `owner` of a session this Hub started on another machine, for tests that need one. */
export const LAUNCH = 'a'.repeat(64)

/**
 * A session as the core describes it: no marks, and a folder not known yet whose key is the
 * session's `cwd`, unless `over` says otherwise. One that runs is its own machine's: for another
 * machine's to be this Hub's, give it an `owner` that `GET /api/launches` answers (`LAUNCH`).
 */
export const sessionOf = (id: string, over: Partial<Session> = {}): Session => {
  const cwd = over.cwd ?? '/w'
  return {
    id,
    agentId: 'A1',
    agentName: 'work',
    kindName: 'Claude Code',
    agentSessionId: `agent-${id}`,
    cwd,
    title: `Title ${id}`,
    updatedAt: 1765000000,
    state: 'ended',
    owner: (over.state ?? 'ended') === 'ended' ? null : 'self',
    turnRunning: false,
    background: [],
    exitReason: null,
    resumable: { ok: true, reason: null },
    agentStatus: 'ok',
    agentHint: null,
    attention: null,
    pinnedAt: null,
    lastSentAt: null,
    folder: {
      key: cwd,
      kind: 'unknown',
      repo: null,
      subpath: null,
      branch: null,
      head: null,
      gitError: null,
      missing: false,
    },
    ...over,
  }
}

/** The compact command as the core lists it (`GET /api/commands`). */
export const COMPACT: CommandSpec = {
  name: 'compact',
  args: '[instructions]',
  description: 'Summarize the conversation to free up context',
  label: 'Compact',
  noun: 'compaction',
  cancellable: true,
  runs: 'agent',
}

/** The resume command, which the web app runs; the fake core lists it only where a test says so. */
export const RESUME: CommandSpec = {
  name: 'resume',
  args: '[search]',
  description: 'Go back to an earlier conversation in this folder',
  label: 'Resume',
  noun: 'resume',
  cancellable: false,
  runs: 'web',
}

/** The plugins command, which the web app runs; listed only where a test says so, as `RESUME`. */
export const PLUGINS: CommandSpec = {
  name: 'plugins',
  args: '[search]',
  description: "Choose this project's plugins",
  label: 'Plugins',
  noun: 'plugins',
  cancellable: false,
  runs: 'web',
}

/** The reload command, which the web app runs; listed only where a test says so, as `RESUME`. */
export const RELOAD: CommandSpec = {
  name: 'reload',
  args: '',
  description: 'Restart the agent so it uses changed settings',
  label: 'Reload',
  noun: 'reload',
  cancellable: false,
  runs: 'web',
}

// The real timers started during a test: a request's deadline (10 seconds or more, `api.ts`),
// a reconnect. One left running would fire in a later test of the same file, once the file runs
// that long (as on a busy machine), and change what that test sees: a request the test left
// unanswered timing out puts the app on "Can't reach" (`session.phase`, shared by every test).
// Each test cancels its own when it ends. Timers a test fakes (`vi.useFakeTimers`) are not
// counted: they replace these while they are on.
const clearRealTimer = globalThis.clearTimeout
let timers = new Set<ReturnType<typeof setTimeout>>()

function keepTimers() {
  timers = new Set()
  const setTimer = globalThis.setTimeout
  const setRepeat = globalThis.setInterval
  vi.stubGlobal('setTimeout', ((...args: Parameters<typeof setTimeout>) => {
    const id = setTimer(...args)
    timers.add(id)
    return id
  }) as unknown as typeof setTimeout)
  vi.stubGlobal('setInterval', ((...args: Parameters<typeof setInterval>) => {
    const id = setRepeat(...args)
    timers.add(id)
    return id
  }) as unknown as typeof setInterval)
}

function clearTimers() {
  for (const id of timers) clearRealTimer(id)
  timers.clear()
}

/** Installs the fake `fetch` around every test, with what the signed-in app asks for. */
export function useFakeCore() {
  beforeEach(() => {
    calls = []
    keepTimers()
    sockets = []
    replies = {}
    resetSession()
    resetSessions()
    resetLock()
    resetNotifications()
    resetSignIns()
    resetServices()
    // The wait for this computer's Hub and the notice it leaves (PRD-35).
    stopWaiting()
    hideToast()
    // A dialog left open by the last test would open again with the app.
    closeDialog()
    setDrawer(false)
    setRightDrawer(false)
    setScreenWidth(1280)
    setTouchPrimary(false)
    FakeIntersectionObserver.all = []
    // New conversation remembers the last working folder here; each test starts without one.
    localStorage.clear()
    // And sessionStorage: the old-format draft and the tabs.
    sessionStorage.clear()
    vi.stubGlobal('fetch', vi.fn(fakeFetch))
    vi.stubGlobal('WebSocket', FakeWebSocket)
    FakeBroadcastChannel.open = []
    vi.stubGlobal('BroadcastChannel', FakeBroadcastChannel)
    FakeXhr.all = []
    // Reports of use and locking, sent by lock.ts (PRD-27).
    answer('POST /api/activity', { status: 204 })
    answer('POST /api/lock', { status: 204 })
    // What Agent settings and the sidebar ask for, unless a test says otherwise.
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/agent-kinds', { status: 200, body: KINDS })
    answer('GET /api/agents/scan', { status: 200, body: { clis: [], candidates: [] } })
    // What This device, where Settings opens, asks for.
    answer('GET /api/devices', { status: 200, body: { devices: [] } })
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'R' } })
    answer('GET /api/launches', { status: 200, body: { owners: [] } })
    answer('GET /api/quotas', { status: 200, body: { seq: 0, quotas: [] } })
    // No other machines (PRD-33), unless a test adds some.
    answer('GET /api/machines', { status: 200, body: { machines: [], configHosts: [] } })
    // This machine's Hub, read with the machines (PRD-33).
    answer('GET /api/hub', { status: 200, body: { api: 1, version: '0.8.0', pid: 1 } })
    // The Hub's command list, read once signed in (PRD-21).
    answer('GET /api/commands', { status: 200, body: { commands: [COMPACT] } })
  })

  afterEach(() => {
    wrapper?.unmount()
    clearTimers()
    resetSessions()
    // One list for the page: a test that read it must not hand it to the next.
    resetTransfers()
    resetDrafts()
    resetEdits()
    resetPrompts()
    clearPromptDrafts()
    vi.unstubAllGlobals()
  })
}
