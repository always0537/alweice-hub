// Notifications on this device (PRD-25): whether they can be turned on here, turning them on and
// off, and connecting this browser's subscription to a new sign-in by itself (decision 15).
//
// - Turning on asks the browser's permission (only when the user presses the button, never on its
//   own: acceptance 12), subscribes to pushes with the core's key and gives the subscription to
//   the core, which sends a test notice (decision 31). `localStorage` remembers that this browser
//   turned them on.
// - Turning off tells the core first, then forgets the remembered `on` (no more connecting by
//   itself, even when the browser keeps its subscription), then unsubscribes.
// - Connecting again: once signed in and unlocked (signing in, unlocking, loading the page), a
//   browser that turned them on and still has its subscription and the permission gives the
//   subscription to the new sign-in (ADR-25-2), quietly. One made with a key other than the
//   core's (the core's key was made again) is dropped instead, and notifications stop.
//
// "The browser has a subscription" is `pushManager.getSubscription()` of the service worker's
// registration (swBridge.ts) not being `null`. Whether the push service said the subscription is
// gone is kept in this module's memory only: after a reload, connecting again gets the same
// answer and notes it again.

import { reactive } from 'vue'
import {
  ApiError,
  deletePushSubscription,
  getPushKey,
  putPushSubscription,
  Unreachable,
} from './api'
import { fromBase64url } from './base64url'
import { lockState, withSystemDialog } from './lock'
import { session } from './session'
import { registration } from './swBridge'
import { texts } from './texts'

export type NotificationStatus =
  | 'unsupported'
  | 'needs_https'
  | 'ios_home_screen'
  | 'blocked'
  | 'off'
  | 'on'
  | 'stopped'

export const notificationState = reactive({
  status: 'off' as NotificationStatus,
  /** What is under way: turning on, turning off, or nothing. */
  busy: null as 'on' | 'off' | null,
  /** Why the last switch failed, as This device of Settings shows it; `null` when it did not. */
  error: null as string | null,
})

/** Where this browser remembers that it turned notifications on: `'on'`, or nothing. */
export const STORAGE_KEY = 'alweice-hub-notifications'

/** The core's public key (base64url), once read. */
let key: string | null = null
let keyLoading: Promise<void> | null = null
/** Whether the core last said the browser's subscription is gone (`PUSH_SUBSCRIPTION_GONE`). */
let gone = false
/** Connecting again under way; answers whether the core took the subscription. */
let connecting: Promise<boolean> | null = null
/**
 * When the device list was last asked for and when connecting again last went through, on one
 * counter (0: not yet). A list asked for before the core took the subscription is out of date.
 */
let tick = 0
let listAskedAt = 0
let connectedAt = 0
/** Bumped on reset: what was under way before then no longer touches the state. */
let generation = 0

const remembered = () => localStorage.getItem(STORAGE_KEY) === 'on'

function onIos(): boolean {
  const ua = navigator.userAgent
  // An iPad asks for the desktop site: a Mac's name, but with a touch screen.
  return ua.includes('iPhone') || (ua.includes('Macintosh') && (navigator.maxTouchPoints ?? 0) > 0)
}

function fromHomeScreen(): boolean {
  return (
    (navigator as { standalone?: boolean }).standalone === true ||
    window.matchMedia('(display-mode: standalone)').matches
  )
}

/**
 * Why this page can't have notifications whatever the user does, or `null`. An `http://` address
 * comes first: on an iPhone, adding it to the Home Screen would not help.
 */
function cannot(): 'needs_https' | 'ios_home_screen' | 'unsupported' | null {
  if (globalThis.isSecureContext !== true) return 'needs_https'
  if (onIos() && !fromHomeScreen()) return 'ios_home_screen'
  if (
    (navigator as { serviceWorker?: unknown }).serviceWorker === undefined ||
    typeof (globalThis as { PushManager?: unknown }).PushManager === 'undefined' ||
    typeof (globalThis as { Notification?: unknown }).Notification === 'undefined'
  ) {
    return 'unsupported'
  }
  return null
}

/** Whether the browser blocks notifications for this site (`false` where it has none). */
export function notificationsBlocked(): boolean {
  return typeof Notification !== 'undefined' && Notification.permission === 'denied'
}

/** The browser's subscription, or `null` (also when it can't say). */
async function currentSubscription(
  reg: ServiceWorkerRegistration,
): Promise<PushSubscription | null> {
  try {
    return await reg.pushManager.getSubscription()
  } catch {
    return null
  }
}

/**
 * Whether `sub` was made with a key other than the core's `publicKey` (the core's key was made
 * again: the Hub reinstalled with its data folder removed). A subscription that does not say
 * its key counts as the same.
 */
function madeWithOtherKey(sub: PushSubscription, publicKey: string): boolean {
  const own = sub.options?.applicationServerKey
  if (own === null || own === undefined) return false
  const mine = new Uint8Array(own)
  const theirs = fromBase64url(publicKey)
  return mine.length !== theirs.length || mine.some((b, i) => b !== theirs[i])
}

/** Reads the core's key, once at a time; a failure leaves `key` at `null`. */
function loadKey(): Promise<void> {
  keyLoading ??= getPushKey()
    .then(
      (k) => {
        key = k
      },
      () => {},
    )
    .finally(() => {
      keyLoading = null
    })
  return keyLoading
}

/**
 * Works out this device's status; `serverSaysOn` is this device's `notifications` in the core's
 * list. Waits for connecting again under way first, and takes the list as on when it was asked
 * for (`noteListAsked`) before connecting again went through: the core has the subscription now.
 * When notifications could be turned on, reads the core's key ahead, so
 * that turning on asks nothing of the core between the permission and the subscription.
 */
export async function refresh(serverSaysOn: boolean): Promise<void> {
  const gen = generation
  if (connecting !== null) await connecting
  if (gen !== generation) return
  // The list was asked for before connecting again went through: the core has it now.
  if (connectedAt > listAskedAt) serverSaysOn = true
  const status = await statusNow(serverSaysOn)
  if (gen !== generation) return
  notificationState.status = status
  if (key === null && (status === 'off' || (status === 'stopped' && !notificationsBlocked()))) {
    await loadKey()
  }
}

async function statusNow(serverSaysOn: boolean): Promise<NotificationStatus> {
  const why = cannot()
  if (why !== null) return why
  const reg = await registration()
  if (reg === null) return 'unsupported'
  if (Notification.permission === 'denied') return remembered() ? 'stopped' : 'blocked'
  const sub = await currentSubscription(reg)
  if (sub !== null && serverSaysOn) return 'on'
  if (remembered() && (sub === null || Notification.permission === 'default' || gone)) {
    return 'stopped'
  }
  return 'off'
}

/** The fixed reason a failed subscription hand-over is shown with (PRD-25 decision 29). */
function reasonFor(e: unknown): string {
  const reasons = texts.notificationsFailReason
  if (e instanceof Unreachable) return reasons.hub
  if (e instanceof ApiError) {
    if (e.code === 'PUSH_SEND_FAILED') return reasons.pushService
    if (e.code === 'PUSH_SERVICE_UNKNOWN') return reasons.serviceUnknown
    if (e.code === 'PUSH_SUBSCRIPTION_GONE') return reasons.gone
  }
  return reasons.browser
}

/**
 * Turns notifications on here: the browser's permission, its subscription, then the core, which
 * sends a test notice. A subscription the browser made stays when the core can't take it: the
 * next press, or connecting again, uses it.
 */
export async function turnOn(): Promise<void> {
  if (notificationState.busy !== null) return
  const gen = generation
  const before = notificationState.status
  notificationState.busy = 'on'
  notificationState.error = null
  const fail = (reason: string) => {
    if (gen === generation) notificationState.error = texts.notificationsTurnOnFailed(reason)
  }
  try {
    // The key before the question, never between the question and the subscription (a phone
    // may count only that much as the user's press).
    if (keyLoading !== null) await keyLoading
    if (key === null) await loadKey()
    if (key === null) return fail(texts.notificationsFailReason.hub)
    const publicKey = key
    const permission = await withSystemDialog(() => Notification.requestPermission())
    if (gen !== generation) return
    if (permission === 'denied') {
      notificationState.status = 'blocked'
      return
    }
    // The question closed without an answer: as before the press.
    if (permission !== 'granted') {
      notificationState.status = before
      return
    }
    const reg = await registration()
    if (reg === null) {
      notificationState.status = 'unsupported'
      return
    }
    let sub: PushSubscription
    try {
      const old = await currentSubscription(reg)
      if (old !== null && (gone || madeWithOtherKey(old, publicKey))) await old.unsubscribe()
      sub = await reg.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: fromBase64url(publicKey),
      })
    } catch {
      return fail(texts.notificationsFailReason.browser)
    }
    if (gen !== generation) return
    localStorage.setItem(STORAGE_KEY, 'on')
    try {
      await putPushSubscription(sub.toJSON(), true)
    } catch (e) {
      if (gen !== generation) return
      if (e instanceof ApiError && e.code === 'PUSH_SUBSCRIPTION_GONE') gone = true
      if (e instanceof ApiError && e.code === 'PUSH_SEND_FAILED') {
        // The core kept the subscription though its test notice did not go out. Failing to turn
        // on means off everywhere: the core forgets it again (quietly) and so does this browser;
        // the browser's subscription stays for the next press.
        try {
          await deletePushSubscription()
        } catch {
          // The error below already says to try again.
        }
        if (gen !== generation) return
        localStorage.removeItem(STORAGE_KEY)
        notificationState.status = 'off'
      }
      return fail(reasonFor(e))
    }
    if (gen !== generation) return
    gone = false
    notificationState.status = 'on'
  } finally {
    if (gen === generation) notificationState.busy = null
  }
}

/**
 * Turns notifications off here: the core first, then what the browser remembers. Off once the
 * core took it, even when the browser fails to unsubscribe.
 */
export async function turnOff(): Promise<void> {
  if (notificationState.busy !== null) return
  const gen = generation
  notificationState.busy = 'off'
  notificationState.error = null
  try {
    try {
      await deletePushSubscription()
    } catch {
      if (gen === generation) notificationState.error = texts.notificationsTurnOffFailed
      return
    }
    if (gen !== generation) return
    localStorage.removeItem(STORAGE_KEY)
    gone = false
    try {
      const reg = await registration()
      const sub = reg === null ? null : await currentSubscription(reg)
      await sub?.unsubscribe()
    } catch {
      // The core sends nothing more and this browser no longer connects it again by itself.
    }
    if (gen !== generation) return
    notificationState.status = 'off'
  } finally {
    if (gen === generation) notificationState.busy = null
  }
}

async function tryConnecting(): Promise<boolean> {
  if (!session.signedIn || lockState.locked || !remembered() || cannot() !== null) return false
  if (Notification.permission !== 'granted') return false
  const reg = await registration()
  if (reg === null) return false
  const sub = await currentSubscription(reg)
  if (sub === null) return false
  const gen = generation
  // The core's key first: a subscription made with another one would be taken, but every push
  // to it refused by the push service (403), which the core does not count as gone.
  if (keyLoading !== null) await keyLoading
  if (key === null) await loadKey()
  if (gen !== generation || key === null) return false
  if (madeWithOtherKey(sub, key)) {
    try {
      await sub.unsubscribe()
    } catch {
      // Stopped all the same: turning on again replaces it.
    }
    if (gen === generation) notificationState.status = 'stopped'
    return false
  }
  try {
    await putPushSubscription(sub.toJSON(), false)
  } catch (e) {
    // Gone: stopped until turned on again. Anything else is tried again next time (signing in,
    // unlocking, loading the page), without a word.
    if (gen === generation && e instanceof ApiError && e.code === 'PUSH_SUBSCRIPTION_GONE') {
      gone = true
      notificationState.status = 'stopped'
    }
    return false
  }
  if (gen !== generation) return false
  gone = false
  connectedAt = ++tick
  notificationState.status = 'on'
  return true
}

/**
 * Gives this browser's subscription to the sign-in, when this browser turned notifications on and
 * still has its subscription and the permission; nothing otherwise. App calls it each time the
 * sign-in is ready and unlocked.
 */
export function connectAgain(): Promise<void> {
  if (connecting === null) {
    const attempt = tryConnecting()
    connecting = attempt
    void attempt.finally(() => {
      if (connecting === attempt) connecting = null
    })
  }
  return connecting.then(() => {})
}

/** The device list is being asked for now (deviceList.ts calls it before reading the list). */
export function noteListAsked(): void {
  listAskedAt = ++tick
}

/** Forgets the state, as on signing out (and between tests). */
export function resetNotifications(): void {
  generation++
  notificationState.status = 'off'
  notificationState.busy = null
  notificationState.error = null
  key = null
  keyLoading = null
  gone = false
  connecting = null
  listAskedAt = 0
  connectedAt = 0
}
