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
  busy: null as 'on' | 'off' | null,
  error: null as string | null,
})

export const STORAGE_KEY = 'alweice-hub-notifications'

let key: string | null = null
let keyLoading: Promise<void> | null = null
let gone = false
let connecting: Promise<boolean> | null = null
let tick = 0
let listAskedAt = 0
let connectedAt = 0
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

/** `http://` first: on an iPhone, adding such a page to the Home Screen would not help. */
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

export function notificationsBlocked(): boolean {
  return typeof Notification !== 'undefined' && Notification.permission === 'denied'
}

async function currentSubscription(
  reg: ServiceWorkerRegistration,
): Promise<PushSubscription | null> {
  try {
    return await reg.pushManager.getSubscription()
  } catch {
    return null
  }
}

function madeWithOtherKey(sub: PushSubscription, publicKey: string): boolean {
  const own = sub.options?.applicationServerKey
  if (own === null || own === undefined) return false
  const mine = new Uint8Array(own)
  const theirs = fromBase64url(publicKey)
  return mine.length !== theirs.length || mine.some((b, i) => b !== theirs[i])
}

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

export async function refresh(serverSaysOn: boolean): Promise<void> {
  const gen = generation
  if (connecting !== null) await connecting
  if (gen !== generation) return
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
    // Not between the question and the subscription: a phone may count only that much as the
    // user's press.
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
        try {
          await deletePushSubscription()
        } catch {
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
  // The push service refuses (403) every push to a subscription made with another key.
  if (keyLoading !== null) await keyLoading
  if (key === null) await loadKey()
  if (gen !== generation || key === null) return false
  if (madeWithOtherKey(sub, key)) {
    try {
      await sub.unsubscribe()
    } catch {
    }
    if (gen === generation) notificationState.status = 'stopped'
    return false
  }
  try {
    await putPushSubscription(sub.toJSON(), false)
  } catch (e) {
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

export function noteListAsked(): void {
  listAskedAt = ++tick
}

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
