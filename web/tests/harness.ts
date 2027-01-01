import { afterEach, beforeEach, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, type Router } from 'vue-router'
import App from '../src/App.vue'
import { makeRouter } from '../src/router'
import {
  API_VERSION,
  type AuthState,
  type CommandSpec,
  type DeviceInfo,
  type Schedule,
  type Session,
  type Terminal,
} from '../src/api'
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
import { resetPulls } from '../src/pulls'
import { resetPrompts } from '../src/prompts'
import { resetSchedules } from '../src/schedules'
import { hideToast } from '../src/toast'
import { closeDialog, setDrawer, setRightDrawer, type SettingsSection } from '../src/ui'

// jsdom 31 has no <dialog>.showModal/close, no Popover API, no scrollIntoView, and never matches
// :focus-visible or :popover-open.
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
// jsdom takes every element with a popover attribute for a closed popover, which cannot be focused.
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
// jsdom has no layout, scrollTo, ResizeObserver, IntersectionObserver or matchMedia.
if (typeof Element.prototype.scrollTo !== 'function') {
  Element.prototype.scrollTo = function () {} as typeof Element.prototype.scrollTo
}
// CodeMirror asks for the place of parts of a text, which jsdom does not have.
if (typeof Range.prototype.getClientRects !== 'function') {
  Range.prototype.getClientRects = () => [] as unknown as DOMRectList
  Range.prototype.getBoundingClientRect = () => new DOMRect()
}
// CodeMirror takes jsdom for Safari, where it finds the selection in a shadow root with this.
if (typeof document.execCommand !== 'function') document.execCommand = () => false
if (typeof window.ResizeObserver !== 'function') {
  window.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver
}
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
export function intersect(el?: Element): void {
  report(true, el)
}
export function leave(el?: Element): void {
  report(false, el)
}
export function intersectAll(): void {
  intersect()
}
let screenWidth = 1280
export function setScreenWidth(px: number) {
  screenWidth = px
}
const TOUCH_QUERY = '(hover: none) and (pointer: coarse)'
let touch = false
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
const matches = Element.prototype.matches
Element.prototype.matches = function (this: Element, selector: string) {
  if (selector === ':focus-visible') return this === document.activeElement
  return matches.call(this, selector)
} as typeof matches

type Answered = {
  status: number
  body?: unknown
  raw?: Uint8Array | ReadableStream<Uint8Array>
  headers?: Record<string, string>
}
export type Reply = Answered | 'network-error' | 'pending' | 'redirect' | { later: Promise<Answered> }
export type Call = { method: string; path: string; headers: Record<string, string>; body?: string }

export let calls: Call[] = []
let replies: Record<string, Reply[]> = {}

export function answer(key: string, ...r: Reply[]) {
  replies[key] = r
}

export const DEVICE: DeviceInfo = {
  id: 'D1',
  name: 'Chrome on Windows',
  passkey: false,
  passkeyAvailable: 'yes',
  passkeySetupFree: false,
}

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

const NO_CHANGES = {
  root: '/w',
  branch: 'main',
  head: '5842fd2',
  target: 'main',
  ahead: 0,
  behind: 0,
  fetchProblem: null,
  uncommitted: { files: [], more: 0 },
  committed: { files: [], more: 0 },
}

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
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/agents\/[^/]+\/account$/.test(path)
  ) {
    reply = { status: 200, body: { email: null } }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+\/api)?\/api\/agents\/[^/]+\/recent-folders$/.test(path)
  ) {
    reply = { status: 200, body: { folders: [] } }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/files\/jobs$/.test(path)
  ) {
    reply = { status: 200, body: { jobs: [] } }
  }
  if (reply === undefined && /^(\/api\/machines\/[^/]+)?\/api\/files\/roots$/.test(path)) {
    if (method === 'GET') reply = { status: 200, body: { folders: [] } }
    if (method === 'POST') reply = { status: 204 }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/git\/changes\?/.test(path)
  ) {
    reply = { status: 200, body: NO_CHANGES }
  }
  if (
    reply === undefined &&
    method === 'POST' &&
    /^(\/api\/machines\/[^/]+)?\/api\/git\/fetch$/.test(path)
  ) {
    reply = { status: 200, body: { problem: null } }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/auto-compact$/.test(path)
  ) {
    reply = { status: 200, body: { threshold: 80 } }
  }
  if (reply === undefined && method === 'GET' && path === '/api/transfers') {
    reply = { status: 200, body: { transfers: [] } }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/agents\/sign-ins$/.test(path)
  ) {
    reply = { status: 200, body: { run: 'R', signIns: [] } }
  }
  if (
    reply === undefined &&
    method === 'POST' &&
    /^(\/api\/machines\/[^/]+)?\/api\/plugins\/check$/.test(path)
  ) {
    reply = { status: 202 }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/agents\/prompts$/.test(path)
  ) {
    reply = { status: 200, body: { prompts: [] } }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/variables$/.test(path)
  ) {
    reply = { status: 200, body: { variables: [], agents: [] } }
  }
  if (
    reply === undefined &&
    method === 'GET' &&
    /^(\/api\/machines\/[^/]+)?\/api\/terminals$/.test(path)
  ) {
    reply = { status: 200, body: { terminals: [] } }
  }
  if (reply === undefined && method === 'POST' && path === '/api/update/check') {
    reply = { status: 204 }
  }
  if (reply === undefined && method === 'GET' && path === '/api/services') {
    reply = { status: 200, body: { services: [] } }
  }
  if (reply === undefined && method === 'POST' && path === '/api/services/refresh') {
    reply = { status: 202, body: {} }
  }
  if (reply === undefined && method === 'GET' && path === '/api/pulls') {
    reply = { status: 200, body: { updating: false, hosts: [], pulls: [] } }
  }
  if (reply === undefined && method === 'POST' && path === '/api/pulls/refresh') {
    reply = { status: 202, body: {} }
  }
  if (reply === undefined && method === 'GET' && path === '/api/schedules') {
    reply = { status: 200, body: { schedules: [], seq: 0 } }
  }
  if (reply === undefined && method === 'GET' && path === '/api/plugins/hub') {
    const list = { git: true, agents: [], marketplaces: [], plugins: [], projects: [], jobs: [] }
    reply = { status: 200, body: list }
  }
  if (reply === undefined) throw new Error(`no answer for ${method} ${path}`)
  if (reply === 'network-error') return Promise.reject(new TypeError('Failed to fetch'))
  if (reply === 'redirect') {
    return Promise.resolve({ type: 'opaqueredirect', ok: false, status: 0 } as Response)
  }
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

export function later(): { reply: Reply; give: (r: Answered) => void } {
  let give!: (r: Answered) => void
  const promise = new Promise<Answered>((resolve) => (give = resolve))
  return { reply: { later: promise }, give }
}

export class FakeWebSocket {
  static readonly CONNECTING = 0
  static readonly OPEN = 1
  static readonly CLOSING = 2
  static readonly CLOSED = 3

  readyState = FakeWebSocket.CONNECTING
  closedWith: number | null = null
  onopen: ((e: Event) => void) | null = null
  onmessage: ((e: { data: string | ArrayBuffer }) => void) | null = null
  onclose: ((e: { code: number }) => void) | null = null
  onerror: ((e: Event) => void) | null = null

  bufferedAmount = 0
  readonly isOfTerminal: boolean
  readonly sent: Record<string, unknown>[] = []

  constructor(readonly url: string) {
    this.isOfTerminal = /\/terminals\/[^/]+\/socket$/.test(url)
    if (this.isOfTerminal) terminalSockets.push(this)
    else sockets.push(this)
  }

  close(code = 1000) {
    this.closedWith = code
    this.readyState = FakeWebSocket.CLOSED
  }

  send(text: string) {
    if (!this.isOfTerminal) throw new Error('the app sends nothing over /api/events')
    this.sent.push(JSON.parse(text) as Record<string, unknown>)
  }

  serverOpen() {
    this.readyState = FakeWebSocket.OPEN
    this.onopen?.(new Event('open'))
  }

  serverSend(message: unknown) {
    this.onmessage?.({ data: JSON.stringify(message) })
  }

  serverSendBytes(bytes: Uint8Array) {
    this.onmessage?.({ data: bytes.slice().buffer })
  }

  serverClose(code = 1006) {
    this.readyState = FakeWebSocket.CLOSED
    this.onclose?.({ code })
  }
}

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

export class FakeXhr {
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

export let sockets: FakeWebSocket[] = []
export let terminalSockets: FakeWebSocket[] = []
export const lastSocket = () => {
  const s = sockets.at(-1)
  if (!s) throw new Error('no WebSocket was opened')
  return s
}

export let wrapper: VueWrapper
export let router: Router

export async function open(path: string) {
  resetConversationCache()
  router = makeRouter(createMemoryHistory())
  // Before mounting: otherwise the router's own first navigation (to /) can win.
  await router.push(path)
  wrapper = mount(App, { global: { plugins: [router] }, attachTo: document.body })
  await settle()
}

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

export async function unfold() {
  for (;;) {
    const folded = wrapper.find('[data-test=group-summary][aria-expanded=false]')
    if (!folded.exists()) return
    await folded.trigger('click')
    await settle()
  }
}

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

export const LAUNCH = 'a'.repeat(64)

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
    returning: false,
    returnNotes: [],
    background: [],
    exitReason: null,
    resumable: { ok: true, reason: null },
    agentStatus: 'ok',
    agentHint: null,
    attention: null,
    pinnedAt: null,
    lastSentAt: null,
    autoCompact: null,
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
    lead: null,
    team: null,
    report: null,
    unread: {},
    asks: [],
    schedule: null,
    ...over,
  }
}

export const aTerminal = (id: string, over: Partial<Terminal> = {}): Terminal => {
  const cwd = over.cwd ?? '/w'
  return {
    id,
    name: `Shell ${id}`,
    shell: 'bash',
    cwd,
    folder: sessionOf(id, { cwd }).folder,
    state: 'running',
    busy: false,
    endReason: null,
    owner: (over.state ?? 'running') === 'ended' ? null : 'self',
    createdAt: 1765000000,
    lastTypedAt: null,
    pinnedAt: null,
    ...over,
  }
}

export const aSchedule = (id: string, over: Partial<Schedule> = {}): Schedule => ({
  id,
  name: `Schedule ${id}`,
  task: 'Run the daily-work skill.',
  cron: '0 7 * * *',
  at: null,
  nextAt: 1765000000,
  machine: 'local',
  machineName: 'main-pc',
  session: null,
  cwd: over.session ? null : '/w',
  agentId: over.session ? null : 'A1',
  agentName: over.session ? null : 'work',
  model: null,
  script: null,
  scriptMinutes: 5,
  paused: null,
  now: null,
  lastCheck: null,
  lastRun: null,
  ...over,
})

export const COMPACT: CommandSpec = {
  name: 'compact',
  args: '[instructions]',
  description: 'Summarize the conversation to free up context',
  label: 'Compact',
  noun: 'compaction',
  cancellable: true,
  runs: 'agent',
}

export const RESUME: CommandSpec = {
  name: 'resume',
  args: '[search]',
  description: 'Go back to an earlier conversation in this folder',
  label: 'Resume',
  noun: 'resume',
  cancellable: false,
  runs: 'web',
}

export const PLUGINS: CommandSpec = {
  name: 'plugins',
  args: '[search]',
  description: "Choose this project's plugins",
  label: 'Plugins',
  noun: 'plugins',
  cancellable: false,
  runs: 'web',
}

export const RELOAD: CommandSpec = {
  name: 'reload',
  args: '',
  description: 'Restart the agent so it uses changed settings',
  label: 'Reload',
  noun: 'reload',
  cancellable: false,
  runs: 'web',
}

// A real timer that a test leaves running would fire in a later test of the same file.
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

export function useFakeCore() {
  beforeEach(() => {
    calls = []
    keepTimers()
    sockets = []
    terminalSockets = []
    replies = {}
    resetSession()
    resetSessions()
    resetLock()
    resetNotifications()
    resetSignIns()
    resetServices()
    resetPulls()
    resetSchedules()
    stopWaiting()
    hideToast()
    closeDialog()
    setDrawer(false)
    setRightDrawer(false)
    setScreenWidth(1280)
    setTouchPrimary(false)
    FakeIntersectionObserver.all = []
    localStorage.clear()
    sessionStorage.clear()
    vi.stubGlobal('fetch', vi.fn(fakeFetch))
    vi.stubGlobal('WebSocket', FakeWebSocket)
    FakeBroadcastChannel.open = []
    vi.stubGlobal('BroadcastChannel', FakeBroadcastChannel)
    FakeXhr.all = []
    answer('POST /api/activity', { status: 204 })
    answer('POST /api/lock', { status: 204 })
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/agent-kinds', { status: 200, body: KINDS })
    answer('GET /api/agents/scan', { status: 200, body: { clis: [], candidates: [] } })
    answer('GET /api/devices', { status: 200, body: { devices: [] } })
    answer('GET /api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'R' } })
    answer('GET /api/launches', { status: 200, body: { owners: [] } })
    answer('GET /api/quotas', { status: 200, body: { seq: 0, quotas: [] } })
    answer('GET /api/machines', { status: 200, body: { machines: [], configHosts: [] } })
    answer('GET /api/hub', { status: 200, body: { api: 1, version: '0.8.0', pid: 1 } })
    answer('GET /api/commands', { status: 200, body: { commands: [COMPACT] } })
  })

  afterEach(() => {
    wrapper?.unmount()
    clearTimers()
    resetSessions()
    resetTransfers()
    resetDrafts()
    resetEdits()
    resetPrompts()
    clearPromptDrafts()
    vi.unstubAllGlobals()
  })
}
