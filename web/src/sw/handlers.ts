// What the service worker does (PRD-25), apart from hooking it up (sw.ts): shows the core's
// pushes as system notifications, unless a tab on this device is looking at that conversation,
// and brings a tab to the conversation when a notification is clicked. It has no `fetch`
// handler: nothing is cached and every request goes to the network (PRD-25 decision 9), so an
// updated Hub is what opens next time.
//
// The repo's TypeScript has only the DOM's types, not the worker's (no ServiceWorkerGlobalScope,
// PushEvent and the like), so the worker is described here by just what it uses. Each function
// takes that scope and the event, which also lets the tests hand in fakes.
//
// It talks to the core only to give it a subscription the browser replaced
// (`pushsubscriptionchange`), with plain `fetch`: the page's api.ts would bring Vue and the page's
// state into the worker.

import { texts } from '../texts'

/** How long a visible tab has to say whether it is looking at the conversation. */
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

/** What to show for a push, and the conversation to ask the tabs about first (if any). */
export interface Notice {
  title: string
  options: NoticeOptions
  ask: string | null
}

const ICONS = { icon: '/icons/icon-192.png', badge: '/icons/badge-96.png' }

type SessionKind = keyof typeof texts.pushKind
const isSessionKind = (kind: unknown): kind is SessionKind =>
  typeof kind === 'string' && Object.hasOwn(texts.pushKind, kind)

/**
 * The notification for a push's content (DESIGN-25 I6): `{ v: 1, kind, session, title }`.
 * Something it cannot read (another version, a field missing, not JSON) still shows one, as
 * every push must: only a core and web app of different versions send that.
 */
export function noticeFor(data: unknown): Notice {
  const push = (typeof data === 'object' && data !== null ? data : {}) as Record<string, unknown>
  if (push.v === 1 && push.kind === 'test') {
    return {
      title: texts.appName,
      options: { body: texts.pushTestBody, ...ICONS, tag: 'alweice-test', data: { session: null } },
      ask: null,
    }
  }
  const { session, title } = push
  if (
    push.v === 1 &&
    isSessionKind(push.kind) &&
    typeof session === 'string' &&
    typeof title === 'string'
  ) {
    return {
      title: title || texts.untitledConversation,
      options: {
        body: texts.pushKind[push.kind],
        ...ICONS,
        // One notice per conversation on this device: a newer one takes its place, and sounds.
        tag: `session-${session}`,
        renotify: true,
        data: { session },
      },
      ask: session,
    }
  }
  return {
    title: texts.appName,
    options: { body: texts.pushOtherBody, ...ICONS, tag: 'alweice-other', data: { session: null } },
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

/**
 * Asks one tab whether it is looking at `session`; no answer within `VIEWING_TIMEOUT_MS`
 * (an older page that does not know the question) counts as no.
 */
function askTab(tab: SwWindow, session: string, newChannel: () => Channel): Promise<boolean> {
  return new Promise((resolve) => {
    const channel = newChannel()
    let settled = false
    const settle = (viewing: boolean) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      channel.port1.onmessage = null
      channel.port1.close()
      resolve(viewing)
    }
    const timer = setTimeout(() => settle(false), VIEWING_TIMEOUT_MS)
    channel.port1.onmessage = (e) => {
      const answer = e.data as { viewing?: unknown } | null
      settle(typeof answer === 'object' && answer !== null && answer.viewing === true)
    }
    try {
      tab.postMessage({ type: 'alweice-viewing?', session }, [channel.port2])
    } catch {
      settle(false)
    }
  })
}

/**
 * Whether a tab in front on this device is looking at `session` (ADR-25-3). Every visible tab
 * is asked at once, including tabs not controlled yet (the first registration); hidden ones are
 * not asked.
 */
async function someTabViews(
  scope: SwScope,
  session: string,
  newChannel: () => Channel,
): Promise<boolean> {
  const tabs = await scope.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const visible = tabs.filter((t) => t.visibilityState === 'visible')
  const answers = await Promise.all(visible.map((t) => askTab(t, session, newChannel)))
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

/** `push`: shows the push unless a tab is looking at its conversation. */
export function onPush(
  scope: SwScope,
  event: PushEventLike,
  newChannel: () => Channel = newMessageChannel,
): void {
  event.waitUntil(showPush(scope, readPush(event.data), newChannel))
}

async function openFromNotice(scope: SwScope, session: string | null): Promise<void> {
  // Most recently focused first.
  const [tab] = await scope.clients.matchAll({ type: 'window', includeUncontrolled: true })
  if (tab === undefined) {
    // The path is made of the conversation's id only, never of what the push said otherwise.
    const path =
      session === null ? '/' : `/sessions/${encodeURIComponent(session)}?from=notification`
    await scope.clients.openWindow(path)
    return
  }
  await tab.focus().catch(() => {})
  if (session !== null) tab.postMessage({ type: 'alweice-open', session })
}

/**
 * `notificationclick`: closes the notice and brings the most recent tab to its conversation,
 * or opens one when there is no tab (DESIGN-25 I8).
 */
export function onNotificationClick(scope: SwScope, event: ClickEventLike): void {
  event.notification.close()
  const data = event.notification.data as { session?: unknown } | null
  const session =
    typeof data === 'object' && data !== null && typeof data.session === 'string'
      ? data.session
      : null
  event.waitUntil(openFromNotice(scope, session))
}

/** base64url (with or without `=`) as bytes. */
function fromBase64url(text: string): Uint8Array<ArrayBuffer> {
  const base64 = text.replace(/-/g, '+').replace(/_/g, '/').replace(/=+$/, '')
  const binary = atob(base64 + '='.repeat((4 - (base64.length % 4)) % 4))
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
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
