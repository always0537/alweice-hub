// What the service worker does (PRD-25), apart from hooking it up (sw.ts): shows the core's
// pushes as system notifications, unless a tab on this device is looking at that conversation,
// and brings a window to the conversation when a notification is clicked. It has no `fetch`
// handler: nothing is cached and every request goes to the network (PRD-25 decision 9), so an
// updated Hub is what opens next time.
//
// A conversation of another machine this Hub manages (PRD-34) comes with that machine's id and
// name: its notice says the machine after what happened ("Needs you · dev-box"), its tag holds
// the machine, and the question to the tabs and the click both carry it, so a tab compares and
// opens the conversation of that machine, never this machine's one with the same id. A
// conversation of this machine is `local` in what goes to the tabs.
//
// A transfer's push (PRD-39 I13) says how it ended or why it is stuck, what went where. Its tag
// is the transfer's, so a newer notice of the same transfer takes the place of the older one.
// Before it shows, the tabs in front are asked whether they have the transfers list open; the
// page answers that (PRD39-S8), and a page that does not know the question counts as no.
//
// A push about plugins (PRD-67) says which were updated, or what could not be updated or checked,
// and on which machine when it is another one. No tab is asked before it shows: the page does not
// say what was updated, so a notice held back would be told nowhere.
//
// On a click every window is asked `{ type: 'alweice-where?', session, machine }`, and answers
// `{ has, main, group }` (PRD-42 I9): whether it has that conversation's tab, whether it is a main
// window, and which main window it belongs with. The worker cannot read what the windows keep in
// localStorage, so it has to ask (ADR-42-3). A transfer's notice asks the same with no
// conversation (`session` empty), only for `main`: a detached window has no transfers list. So does
// one about plugins: which machine's page opens is for a main window.
//
// The repo's TypeScript has only the DOM's types, not the worker's (no ServiceWorkerGlobalScope,
// PushEvent and the like), so the worker is described here by just what it uses. Each function
// takes that scope and the event, which also lets the tests hand in fakes.
//
// It talks to the core only to give it a subscription the browser replaced
// (`pushsubscriptionchange`), with plain `fetch`: the page's api.ts would bring Vue and the page's
// state into the worker (its types alone are taken). paths.ts gives the addresses and tags the
// page uses too.

import type { MachineId } from '../api'
import { fromBase64url } from '../base64url'
import { noticeTag, sessionPath } from '../paths'
import { noticeReason, type NoticeWhy } from '../pluginFailures'
import type { Installable } from '../plugins'
import { texts } from '../texts'

/**
 * How long a tab has to answer. On a click too: browsers let the worker focus a window only for a
 * short time after it.
 */
export const VIEWING_TIMEOUT_MS = 300

/** `NotificationOptions` lacks `renotify` in the DOM types. */
export type NoticeOptions = NotificationOptions & { renotify?: boolean }

/** A tab, as `clients.matchAll({ type: 'window' })` gives it. */
export interface SwWindow {
  readonly visibilityState: DocumentVisibilityState
  postMessage(message: unknown, transfer?: Transferable[]): void
  focus(): Promise<unknown>
}

/** What `MessageChannel` gives: the worker listens on `port1` and sends `port2` to the tab. */
export interface Channel {
  readonly port1: { onmessage: ((e: MessageEvent) => void) | null; close(): void }
  readonly port2: Transferable
}

export interface ExtendableEventLike {
  waitUntil(promise: Promise<unknown>): void
}

export interface PushEventLike extends ExtendableEventLike {
  /** The decrypted push; `null` when it carried nothing. */
  readonly data: { json(): unknown } | null
}

export interface ClickEventLike extends ExtendableEventLike {
  readonly notification: { readonly data: unknown; close(): void }
}

/** A push subscription, as far as it is used: what goes to the core. */
export interface SubscriptionLike {
  toJSON(): object
}

export interface SubscriptionChangeEventLike extends ExtendableEventLike {
  /** The browser's new subscription; often missing (Chrome). */
  readonly newSubscription?: SubscriptionLike | null
  readonly oldSubscription?: SubscriptionLike | null
}

/** The service worker's global scope, as far as it is used. */
export interface SwScope {
  readonly clients: {
    matchAll(options: { type: 'window'; includeUncontrolled: boolean }): Promise<readonly SwWindow[]>
    openWindow(url: string): Promise<unknown>
    claim(): Promise<void>
  }
  readonly registration: {
    showNotification(title: string, options: NoticeOptions): Promise<void>
    readonly pushManager: {
      subscribe(options: {
        userVisibleOnly: boolean
        applicationServerKey: Uint8Array<ArrayBuffer>
      }): Promise<SubscriptionLike>
    }
  }
  skipWaiting(): Promise<void>
  fetch(input: string, init?: RequestInit): Promise<Response>
  addEventListener(type: 'install', listener: (e: ExtendableEventLike) => void): void
  addEventListener(type: 'activate', listener: (e: ExtendableEventLike) => void): void
  addEventListener(type: 'push', listener: (e: PushEventLike) => void): void
  addEventListener(type: 'notificationclick', listener: (e: ClickEventLike) => void): void
  addEventListener(
    type: 'pushsubscriptionchange',
    listener: (e: SubscriptionChangeEventLike) => void,
  ): void
}

/** A conversation of a machine, as the worker asks the tabs about it and opens it. */
export interface NoticeOf {
  session: string
  machine: MachineId
}

/** What the tabs are asked about before a notice shows: a conversation, or the transfers list. */
export type Ask = ({ kind: 'session' } & NoticeOf) | { kind: 'transfers' }

/** What to show for a push, and what to ask the tabs about first (if anything). */
export interface Notice {
  title: string
  options: NoticeOptions
  ask: Ask | null
}

const ICONS = { icon: '/icons/icon-192.png', badge: '/icons/badge-96.png' }

type SessionKind = keyof typeof texts.pushKind
const isSessionKind = (kind: unknown): kind is SessionKind =>
  typeof kind === 'string' && Object.hasOwn(texts.pushKind, kind)

type TransferEvent = keyof typeof texts.pushTransfer
const isTransferEvent = (event: unknown): event is TransferEvent =>
  typeof event === 'string' && Object.hasOwn(texts.pushTransfer, event)

const isNameOrNull = (v: unknown): v is string | null => v === null || typeof v === 'string'

/**
 * What a transfer's body adds after "what → where": how many failed (`partial`), or why it waits
 * (`stuck`); `undefined` when it cannot be read.
 */
function transferTail(push: Record<string, unknown>): string | undefined {
  if (push.event === 'partial') {
    return typeof push.failed === 'number' ? texts.pushTransferFailed(push.failed) : undefined
  }
  if (push.event !== 'stuck') return ''
  const wait = push.wait as { machine?: unknown; why?: unknown; need?: unknown } | null
  if (typeof wait !== 'object' || wait === null || !isNameOrNull(wait.machine)) return undefined
  const machine = wait.machine ?? texts.localMachine
  switch (wait.why) {
    // The user cannot tell the two connections apart.
    case 'offline':
    case 'link':
      return texts.pushTransferOffline(machine)
    case 'updating':
      return texts.pushTransferUpdating(machine)
    case 'incompatible':
      return typeof wait.need === 'string'
        ? texts.pushTransferNeeds(machine, wait.need)
        : undefined
    default:
      return undefined
  }
}

/**
 * The notification for a transfer's push (DESIGN-39 I13): `{ v: 1, kind: 'transfer', event, id,
 * name, to }`, with `failed` when partly done and `wait` when stuck; a machine `null` is this
 * one. `undefined` when it cannot be read.
 */
function transferNotice(push: Record<string, unknown>): Notice | undefined {
  const { id, name, to } = push
  if (
    !isTransferEvent(push.event) ||
    typeof id !== 'string' ||
    typeof name !== 'string' ||
    !isNameOrNull(to)
  ) {
    return undefined
  }
  const tail = transferTail(push)
  if (tail === undefined) return undefined
  return {
    title: texts.pushTransfer[push.event],
    options: {
      body: texts.pushTransferBody(name, to ?? texts.localMachine) + tail,
      ...ICONS,
      tag: `transfer-${id}`,
      renotify: true,
      data: { transfers: true },
    },
    ask: { kind: 'transfers' },
  }
}

/**
 * The push's `machine`: `null` when there is none (a conversation of this machine), `undefined`
 * when it is there but not `{ id, name }` as strings.
 */
function machineOf(push: Record<string, unknown>): { id: string; name: string } | null | undefined {
  if (!Object.hasOwn(push, 'machine')) return null
  const m = push.machine as { id?: unknown; name?: unknown } | null
  return typeof m === 'object' && m !== null && typeof m.id === 'string' && typeof m.name === 'string'
    ? { id: m.id, name: m.name }
    : undefined
}

type Fields = Record<string, unknown>
const isFields = (v: unknown): v is Fields => typeof v === 'object' && v !== null
const isListOf = <T>(v: unknown, is: (item: unknown) => item is T): v is T[] =>
  Array.isArray(v) && v.every(is)
const isText = (v: unknown): v is string => typeof v === 'string'

interface UpdatedPlugin {
  name: string
  version: string | null
  off: string[]
}
const isUpdatedPlugin = (v: unknown): v is UpdatedPlugin =>
  isFields(v) && isText(v.name) && isNameOrNull(v.version) && isListOf(v.off, isText)

interface Problem {
  kind: 'update' | 'check'
  name: string
  why?: unknown
}
const isProblem = (v: unknown): v is Problem =>
  isFields(v) && (v.kind === 'update' || v.kind === 'check') && isText(v.name)

const isAgentFailure = (v: unknown): v is { agent: string; message: string } =>
  isFields(v) && isText(v.agent) && isText(v.message)

/** Why `problem` failed; `undefined` when it cannot be read. */
function whyOf({ kind, why }: Problem): NoticeWhy | undefined {
  if (!isFields(why) || !isText(why.code) || !isText(why.message)) return undefined
  const { code, message, blocked, extras, failures } = why
  if (kind === 'update' && code === 'CANT_INSTALL') {
    if (!isText(blocked) || !isListOf(extras, isText)) return undefined
    // One a newer core added is said as `unreadable` is, as on the page.
    return { code, message, blocked: blocked as Installable, extras }
  }
  if (kind === 'update' && code === 'AGENTS_FAILED') {
    if (!isListOf(failures, isAgentFailure) || failures.length === 0) return undefined
    return { code, message, failures }
  }
  return { code, message }
}

/** The title and the body for `problems`, of which `more` did not fit in the push. */
function problemsText(
  problems: Problem[],
  more: number,
  machineName: string,
): { title: string; body: string } | undefined {
  const words = texts.pushPlugins
  const [first] = problems
  if (first === undefined) return undefined
  if (problems.length === 1 && more === 0) {
    const why = whyOf(first)
    if (why === undefined) return undefined
    return {
      title: first.kind === 'update' ? words.couldntUpdate(first.name) : words.couldntCheck(first.name),
      body: noticeReason(first.kind, why, machineName),
    }
  }
  const updates = problems.filter(({ kind }) => kind === 'update').length
  // The core leaves the last ones out, and those about updates come first: with one of these here,
  // what is missing can be of either kind; with none, it is all checks.
  const title =
    updates === 0
      ? words.couldntCheckMany
      : more === 0 && updates === problems.length
        ? words.couldntUpdateMany(updates)
        : words.couldntUpdateSome
  return { title, body: words.list(problems.map(({ name }) => name), more) }
}

/**
 * The notification for a push about plugins (DESIGN-67 I5): `{ v: 1, kind: 'plugins', id, event,
 * more }`, with `plugins` when `updated` or `problems` when `failed`, and `machine` as a
 * conversation's has. `undefined` when it cannot be read.
 */
function pluginsNotice(push: Fields): Notice | undefined {
  const { id, event, plugins, problems, more = 0 } = push
  const machine = machineOf(push)
  if (!isText(id) || machine === undefined) return undefined
  if (typeof more !== 'number' || !Number.isInteger(more) || more < 0) return undefined
  let said: { title: string; body: string } | undefined
  if (event === 'updated' && isListOf(plugins, isUpdatedPlugin) && plugins.length > 0) {
    const words = texts.pushPlugins
    const names = plugins.map(({ name, version, off }) => words.plugin(name, version, off))
    said = { title: words.updated, body: words.list(names, more) }
  } else if (event === 'failed' && isListOf(problems, isProblem)) {
    said = problemsText(problems, more, machine?.name ?? texts.thisComputer)
  }
  if (said === undefined) return undefined
  return {
    title: machine === null ? said.title : texts.pushKindOn(said.title, machine.name),
    options: {
      body: said.body,
      ...ICONS,
      tag: `plugins-${id}`,
      renotify: true,
      data: { plugins: true, machine: machine?.id ?? 'local' },
    },
    ask: null,
  }
}

/**
 * The notification for a push's content (DESIGN-25 I6): `{ v: 1, kind, session, title }`, and
 * `machine: { id, name }` for another machine's conversation (DESIGN-34 I3). Something it cannot
 * read (another version, a field missing, not JSON) still shows one, as every push must: only a
 * core and web app of different versions send that. For the click, `data` has `session` and
 * `machine` (`null` for this machine's), or `transfers: true` for a transfer's notice, or
 * `plugins: true` and `machine` (`local` for this one) for one about plugins.
 */
export function noticeFor(data: unknown): Notice {
  const push = (typeof data === 'object' && data !== null ? data : {}) as Record<string, unknown>
  if (push.v === 1 && push.kind === 'test') {
    return {
      title: texts.appName,
      options: {
        body: texts.pushTestBody,
        ...ICONS,
        tag: 'alweice-test',
        data: { session: null, machine: null },
      },
      ask: null,
    }
  }
  if (push.v === 1 && push.kind === 'transfer') {
    const notice = transferNotice(push)
    if (notice !== undefined) return notice
  }
  if (push.v === 1 && push.kind === 'plugins') {
    const notice = pluginsNotice(push)
    if (notice !== undefined) return notice
  }
  const { session, title } = push
  const machine = machineOf(push)
  if (
    push.v === 1 &&
    isSessionKind(push.kind) &&
    typeof session === 'string' &&
    typeof title === 'string' &&
    machine !== undefined
  ) {
    const kind = texts.pushKind[push.kind]
    const m: MachineId = machine?.id ?? 'local'
    return {
      title: title || texts.untitledConversation,
      options: {
        // The machine's name goes in the body only, as text.
        body: machine === null ? kind : texts.pushKindOn(kind, machine.name),
        ...ICONS,
        // One notice per conversation on this device: a newer one takes its place, and sounds.
        tag: noticeTag(m, session),
        renotify: true,
        data: { session, machine: machine?.id ?? null },
      },
      ask: { kind: 'session', session, machine: m },
    }
  }
  return {
    title: texts.appName,
    options: {
      body: texts.pushOtherBody,
      ...ICONS,
      tag: 'alweice-other',
      data: { session: null, machine: null },
    },
    ask: null,
  }
}

/** The push's content: its JSON, or `null` when it has none or it is not JSON. */
function readPush(data: PushEventLike['data']): unknown {
  if (data === null) return null
  try {
    return data.json()
  } catch {
    return null
  }
}

const newMessageChannel = (): Channel => new MessageChannel()

/** The question to a tab: whether it is looking at that conversation, or at the transfers list. */
const questionFor = (ask: Ask) =>
  ask.kind === 'session'
    ? { type: 'alweice-viewing?', session: ask.session, machine: ask.machine }
    : { type: 'alweice-viewing-transfers?' }

/**
 * Asks one tab `question`: what `read` makes of its answer, or of `undefined` without one within
 * `VIEWING_TIMEOUT_MS` (an older page that does not know the question, a frozen one).
 */
function askTab<T>(
  tab: SwWindow,
  question: object,
  read: (answer: unknown) => T,
  newChannel: () => Channel,
): Promise<T> {
  return new Promise((resolve) => {
    const channel = newChannel()
    let settled = false
    const settle = (answer: unknown) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      channel.port1.onmessage = null
      channel.port1.close()
      resolve(read(answer))
    }
    const timer = setTimeout(() => settle(undefined), VIEWING_TIMEOUT_MS)
    channel.port1.onmessage = (e) => settle(e.data)
    try {
      tab.postMessage(question, [channel.port2])
    } catch {
      settle(undefined)
    }
  })
}

const isViewing = (answer: unknown): boolean =>
  typeof answer === 'object' && answer !== null && 'viewing' in answer && answer.viewing === true

/**
 * Whether a tab in front on this device is looking at what `ask` is about (ADR-25-3). Every
 * visible tab is asked at once, including tabs not controlled yet (the first registration);
 * hidden ones are not asked.
 */
async function someTabViews(
  scope: SwScope,
  ask: Ask,
  newChannel: () => Channel,
): Promise<boolean> {
  const tabs = await scope.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const visible = tabs.filter((t) => t.visibilityState === 'visible')
  const answers = await Promise.all(visible.map((t) => askTab(t, questionFor(ask), isViewing, newChannel)))
  return answers.includes(true)
}

async function showPush(scope: SwScope, data: unknown, newChannel: () => Channel): Promise<void> {
  const notice = noticeFor(data)
  if (notice.ask !== null && (await someTabViews(scope, notice.ask, newChannel))) return
  await scope.registration.showNotification(notice.title, notice.options)
}

/** `install`: the new version takes over without waiting for every tab to close. */
export function onInstall(scope: SwScope): void {
  void scope.skipWaiting()
}

/** `activate`: controls the open tabs at once, the first registration's too. */
export function onActivate(scope: SwScope, event: ExtendableEventLike): void {
  event.waitUntil(scope.clients.claim())
}

/** `push`: shows the push unless a tab is looking at what it is about. */
export function onPush(
  scope: SwScope,
  event: PushEventLike,
  newChannel: () => Channel = newMessageChannel,
): void {
  event.waitUntil(showPush(scope, readPush(event.data), newChannel))
}

/** Where a click on a notice goes: a conversation, the transfers list, the plugins of a machine. */
type Target = Ask | { kind: 'plugins'; machine: MachineId }
/** `null`: just the Hub. */
type OpenTo = Target | null

/** What a window says of itself when a notice is clicked. */
interface Where {
  has: boolean
  main: boolean
  group: string
}

/** Without an answer it can read: an older page, which is always a whole Hub. */
function whereOf(answer: unknown): Where {
  const { has, main, group } = (answer ?? {}) as Record<keyof Where, unknown>
  return typeof has === 'boolean' && typeof main === 'boolean' && typeof group === 'string'
    ? { has, main, group }
    : { has: false, main: true, group: '' }
}

/**
 * The window a clicked notice goes to (PRD-42 decision 23), of `tabs`, the most recently used
 * first: the one with the conversation, in the most recently used group that has it; else the
 * most recent main window; else the most recent one. For the transfers list and the plugins only a
 * main window.
 */
async function pickTab(
  tabs: readonly SwWindow[],
  open: Target,
  newChannel: () => Channel,
): Promise<SwWindow | undefined> {
  const { session, machine } = open.kind === 'session' ? open : { session: '', machine: 'local' }
  const question = { type: 'alweice-where?', session, machine }
  const asked = await Promise.all(
    tabs.map(async (tab) => ({ tab, ...(await askTab(tab, question, whereOf, newChannel)) })),
  )
  const main = asked.find((w) => w.main)?.tab
  if (open.kind !== 'session') return main
  // A group is as recent as its most recent window, which need not be the one that has it.
  const groups = [...new Set(asked.map((w) => w.group))]
  const having = groups
    .map((group) => asked.find((w) => w.has && w.group === group))
    .find((w) => w !== undefined)
  return having?.tab ?? main ?? tabs[0]
}

/**
 * The address that opens `open`. Fixed, or made of the machine's and the conversation's ids only:
 * never of what the push said otherwise.
 */
function addressOf(open: OpenTo): string {
  switch (open?.kind) {
    case 'session':
      return `${sessionPath(open.machine, open.session)}?from=notification`
    case 'transfers':
      return '/?transfers'
    case 'plugins':
      return `/?plugins=${encodeURIComponent(open.machine)}`
    default:
      return '/'
  }
}

function messageFor(open: Target): object {
  switch (open.kind) {
    case 'session':
      return { type: 'alweice-open', session: open.session, machine: open.machine }
    case 'transfers':
      return { type: 'alweice-open-transfers' }
    case 'plugins':
      return { type: 'alweice-open-plugins', machine: open.machine }
  }
}

async function openFromNotice(
  scope: SwScope,
  open: OpenTo,
  newChannel: () => Channel,
): Promise<void> {
  // Most recently focused first.
  const tabs = await scope.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const tab = open === null ? tabs[0] : await pickTab(tabs, open, newChannel)
  if (tab === undefined) {
    await scope.clients.openWindow(addressOf(open))
    return
  }
  await tab.focus().catch(() => {})
  if (open !== null) tab.postMessage(messageFor(open))
}

interface NoticeData {
  session?: unknown
  machine?: unknown
  transfers?: unknown
  plugins?: unknown
}

function targetOf(data: NoticeData | null): OpenTo {
  if (typeof data !== 'object' || data === null) return null
  const machine = typeof data.machine === 'string' ? data.machine : 'local'
  if (data.transfers === true) return { kind: 'transfers' }
  if (data.plugins === true) return { kind: 'plugins', machine }
  return typeof data.session === 'string' ? { kind: 'session', session: data.session, machine } : null
}

/**
 * `notificationclick`: closes the notice and brings a window (`pickTab`) to its conversation, or to
 * the transfers list or the plugins for a notice about those, or opens one when there is none for it
 * (DESIGN-25 I8, DESIGN-39 I15, DESIGN-67 I6). A notice about none of them brings the most recent
 * window, unasked. A `machine` that is not a string (a notice an older worker showed has none) is
 * this machine.
 */
export function onNotificationClick(
  scope: SwScope,
  event: ClickEventLike,
  newChannel: () => Channel = newMessageChannel,
): void {
  event.notification.close()
  const open = targetOf(event.notification.data as NoticeData | null)
  event.waitUntil(openFromNotice(scope, open, newChannel))
}

async function resubscribe(scope: SwScope, event: SubscriptionChangeEventLike): Promise<void> {
  try {
    let sub = event.newSubscription ?? null
    if (sub === null) {
      const res = await scope.fetch('/api/push/key', { credentials: 'same-origin' })
      if (!res.ok) return
      const { publicKey } = (await res.json()) as { publicKey: string }
      sub = await scope.registration.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: fromBase64url(publicKey),
      })
    }
    await scope.fetch('/api/push/subscription', {
      method: 'PUT',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ...sub.toJSON(), test: false }),
    })
  } catch {
    // Not tried again here: the page connects the new subscription again on its next load or
    // unlock (the browser has it, and the page still remembers turning notifications on).
  }
}

/**
 * `pushsubscriptionchange`: the browser replaced (or dropped) the subscription; the new one goes to
 * the core (DESIGN-25 I10). Without a new one given, the worker subscribes again with the core's
 * key. Locked (423), signed out or unreachable: given up, quietly. Only a registration that has a
 * subscription gets this event, so whether this device turned notifications on is not asked.
 */
export function onSubscriptionChange(scope: SwScope, event: SubscriptionChangeEventLike): void {
  event.waitUntil(resubscribe(scope, event))
}
