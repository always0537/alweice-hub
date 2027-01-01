// A worker cannot read localStorage, so it asks the windows.
// TypeScript's DOM types have no service worker scope or events, so they are described here.

import type { MachineId } from '../api'
import { fromBase64url } from '../base64url'
import { noticeTag, sessionPath } from '../paths'
import { noticeReason, type NoticeWhy } from '../pluginFailures'
import type { Installable } from '../plugins'
import { texts } from '../texts'

/** Browsers let the worker focus a window only for a short time after a click. */
export const VIEWING_TIMEOUT_MS = 300

/** `NotificationOptions` lacks `renotify` in the DOM types. */
export type NoticeOptions = NotificationOptions & { renotify?: boolean }

export interface SwWindow {
  readonly visibilityState: DocumentVisibilityState
  postMessage(message: unknown, transfer?: Transferable[]): void
  focus(): Promise<unknown>
}

export interface Channel {
  readonly port1: { onmessage: ((e: MessageEvent) => void) | null; close(): void }
  readonly port2: Transferable
}

export interface ExtendableEventLike {
  waitUntil(promise: Promise<unknown>): void
}

export interface PushEventLike extends ExtendableEventLike {
  readonly data: { json(): unknown } | null
}

export interface ClickEventLike extends ExtendableEventLike {
  readonly notification: { readonly data: unknown; close(): void }
}

export interface SubscriptionLike {
  toJSON(): object
}

export interface SubscriptionChangeEventLike extends ExtendableEventLike {
  /** The browser's new subscription; often missing (Chrome). */
  readonly newSubscription?: SubscriptionLike | null
  readonly oldSubscription?: SubscriptionLike | null
}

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

export interface NoticeOf {
  session: string
  machine: MachineId
}

export type Ask = ({ kind: 'session' } & NoticeOf) | { kind: 'transfers' }

export interface Notice {
  title: string
  options: NoticeOptions
  ask: Ask | null
}

const ICONS = { icon: '/icons/icon-192.png', badge: '/icons/badge-96.png' }

type SessionKind = keyof typeof texts.pushKind
const isSessionKind = (kind: unknown): kind is SessionKind =>
  typeof kind === 'string' && Object.hasOwn(texts.pushKind, kind)

type FailedFor = keyof typeof texts.pushFailedFor
const isFailedFor = (reason: unknown): reason is FailedFor =>
  typeof reason === 'string' && Object.hasOwn(texts.pushFailedFor, reason)

const kindText = (kind: SessionKind, reason: unknown): string =>
  kind === 'failed' && isFailedFor(reason) ? texts.pushFailedFor[reason] : texts.pushKind[kind]

type TransferEvent = keyof typeof texts.pushTransfer
const isTransferEvent = (event: unknown): event is TransferEvent =>
  typeof event === 'string' && Object.hasOwn(texts.pushTransfer, event)

const isNameOrNull = (v: unknown): v is string | null => v === null || typeof v === 'string'

function transferTail(push: Record<string, unknown>): string | undefined {
  if (push.event === 'partial') {
    return typeof push.failed === 'number' ? texts.pushTransferFailed(push.failed) : undefined
  }
  if (push.event !== 'stuck') return ''
  const wait = push.wait as { machine?: unknown; why?: unknown; need?: unknown } | null
  if (typeof wait !== 'object' || wait === null || !isNameOrNull(wait.machine)) return undefined
  const machine = wait.machine ?? texts.localMachine
  switch (wait.why) {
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

function whyOf({ kind, why }: Problem): NoticeWhy | undefined {
  if (!isFields(why) || !isText(why.code) || !isText(why.message)) return undefined
  const { code, message, blocked, extras, failures } = why
  if (kind === 'update' && code === 'CANT_INSTALL') {
    if (!isText(blocked) || !isListOf(extras, isText)) return undefined
    return { code, message, blocked: blocked as Installable, extras }
  }
  if (kind === 'update' && code === 'AGENTS_FAILED') {
    if (!isListOf(failures, isAgentFailure) || failures.length === 0) return undefined
    return { code, message, failures }
  }
  return { code, message }
}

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
  const title =
    updates === 0
      ? words.couldntCheckMany
      : more === 0 && updates === problems.length
        ? words.couldntUpdateMany(updates)
        : words.couldntUpdateSome
  return { title, body: words.list(problems.map(({ name }) => name), more) }
}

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

function hubUpdateNotice(push: Fields): Notice | undefined {
  if (push.machine === undefined) return undefined
  const machine = push.machine === null ? null : machineOf(push)
  if (machine === undefined) return undefined
  let said: { title: string; body: string }
  if (push.status === 'done' && isText(push.version)) {
    said = {
      title: texts.pushHubUpdated(push.version),
      body: machine?.name ?? texts.localMachine,
    }
  } else if (push.status === 'failed' && isText(push.message)) {
    said = { title: texts.pushHubNotUpdated, body: push.message }
  } else {
    return undefined
  }
  return {
    title: machine === null ? said.title : texts.pushKindOn(said.title, machine.name),
    options: {
      body: said.body,
      ...ICONS,
      tag: `hub-update-${machine?.id ?? 'local'}`,
      renotify: true,
      data: { hub: true },
    },
    ask: null,
  }
}

function scheduleNotice(push: Fields): Notice | undefined {
  const { schedule, name, waitsFor } = push
  if (!isText(schedule) || !isText(name) || name === '') return undefined
  return {
    title: name,
    options: {
      body: isText(waitsFor) ? texts.pushScheduleWaits(waitsFor) : texts.pushKind.failed,
      ...ICONS,
      tag: `schedule-${schedule}`,
      renotify: true,
      data: { schedule },
    },
    ask: null,
  }
}

/** Something it cannot read still shows a notice: browsers want one for every push. */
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
  if (push.v === 1 && push.kind === 'hub-update') {
    const notice = hubUpdateNotice(push)
    if (notice !== undefined) return notice
  }
  if (push.v === 1 && push.kind === 'schedule') {
    const notice = scheduleNotice(push)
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
    const kind = kindText(push.kind, push.reason)
    const m: MachineId = machine?.id ?? 'local'
    return {
      title: title || texts.untitledConversation,
      options: {
        body: machine === null ? kind : texts.pushKindOn(kind, machine.name),
        ...ICONS,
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

function readPush(data: PushEventLike['data']): unknown {
  if (data === null) return null
  try {
    return data.json()
  } catch {
    return null
  }
}

const newMessageChannel = (): Channel => new MessageChannel()

const questionFor = (ask: Ask) =>
  ask.kind === 'session'
    ? { type: 'alweice-viewing?', session: ask.session, machine: ask.machine }
    : { type: 'alweice-viewing-transfers?' }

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

export function onInstall(scope: SwScope): void {
  void scope.skipWaiting()
}

export function onActivate(scope: SwScope, event: ExtendableEventLike): void {
  event.waitUntil(scope.clients.claim())
}

export function onPush(
  scope: SwScope,
  event: PushEventLike,
  newChannel: () => Channel = newMessageChannel,
): void {
  event.waitUntil(showPush(scope, readPush(event.data), newChannel))
}

type Target =
  | Ask
  | { kind: 'plugins'; machine: MachineId }
  | { kind: 'hub' }
  | { kind: 'schedule'; schedule: string }
type OpenTo = Target | null

interface Where {
  has: boolean
  main: boolean
  group: string
}

function whereOf(answer: unknown): Where {
  const { has, main, group } = (answer ?? {}) as Record<keyof Where, unknown>
  return typeof has === 'boolean' && typeof main === 'boolean' && typeof group === 'string'
    ? { has, main, group }
    : { has: false, main: true, group: '' }
}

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
  const groups = [...new Set(asked.map((w) => w.group))]
  const having = groups
    .map((group) => asked.find((w) => w.has && w.group === group))
    .find((w) => w !== undefined)
  return having?.tab ?? main ?? tabs[0]
}

/** Made of ids only, never of anything else the push said. */
function addressOf(open: OpenTo): string {
  switch (open?.kind) {
    case 'session':
      return `${sessionPath(open.machine, open.session)}?from=notification`
    case 'transfers':
      return '/?transfers'
    case 'plugins':
      return `/?plugins=${encodeURIComponent(open.machine)}`
    case 'schedule':
      return `/?schedule=${encodeURIComponent(open.schedule)}`
    default:
      return '/'
  }
}

function messageFor(open: Target): object | null {
  switch (open.kind) {
    case 'session':
      return { type: 'alweice-open', session: open.session, machine: open.machine }
    case 'transfers':
      return { type: 'alweice-open-transfers' }
    case 'plugins':
      return { type: 'alweice-open-plugins', machine: open.machine }
    case 'schedule':
      return { type: 'alweice-open-schedule', schedule: open.schedule }
    case 'hub':
      return null
  }
}

async function openFromNotice(
  scope: SwScope,
  open: OpenTo,
  newChannel: () => Channel,
): Promise<void> {
  // `matchAll` gives the most recently focused first.
  const tabs = await scope.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const tab = open === null ? tabs[0] : await pickTab(tabs, open, newChannel)
  if (tab === undefined) {
    await scope.clients.openWindow(addressOf(open))
    return
  }
  await tab.focus().catch(() => {})
  const message = open === null ? null : messageFor(open)
  if (message !== null) tab.postMessage(message)
}

interface NoticeData {
  session?: unknown
  machine?: unknown
  transfers?: unknown
  plugins?: unknown
  hub?: unknown
  schedule?: unknown
}

function targetOf(data: NoticeData | null): OpenTo {
  if (typeof data !== 'object' || data === null) return null
  const machine = typeof data.machine === 'string' ? data.machine : 'local'
  if (data.transfers === true) return { kind: 'transfers' }
  if (data.plugins === true) return { kind: 'plugins', machine }
  if (data.hub === true) return { kind: 'hub' }
  if (typeof data.schedule === 'string') return { kind: 'schedule', schedule: data.schedule }
  return typeof data.session === 'string' ? { kind: 'session', session: data.session, machine } : null
}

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
  }
}

export function onSubscriptionChange(scope: SwScope, event: SubscriptionChangeEventLike): void {
  event.waitUntil(resubscribe(scope, event))
}
