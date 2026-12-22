// Locking the page when it is not used (PRD-27). The core decides too (ADR-27-1, ADR-27-3): this
// browser tells it of use (`POST /api/activity`, at most every `min(15, lockAfterSecs / 20)`
// seconds, the last use always sent), and locks the page itself once the last use is
// `lockAfterSecs` old. A phone or tablet (`touchPrimary()`) also locks as soon as the page goes to
// the background. Whenever the page locks for a reason of its own (no use, Lock now, a phone
// leaving), it sends `POST /api/lock`, so that the core locks at the same time; a lock the core
// reported (a 423, the events' 4423, `locked: true` in the auth state) is not sent back.
//
// What counts as use: a key, a press of the pointer, the wheel, a touch, in this page. Not
// `scroll` (the conversation scrolls itself when a message arrives), not the mouse moving, not
// focus, not what the core sends, and not messages from a picture's frame (a page an agent wrote
// could send them to keep the device unlocked forever). Nothing counts while locked.
//
// Every check takes `Date.now()` minus the last use, never a timer's count: a timer runs every
// second, and coming back to the page (visible again, `pageshow`, `focus`, `online`) checks at
// once, so after the machine slept the first moment back is already right.
//
// The tabs of this address (same origin) tell each other over a BroadcastChannel
// (`alweice-lock`): `{type: 'activity', at}` for a use (the latest of the two counts; only the tab
// used reports it to the core), `{type: 'lock'}` (the other tabs lock without telling the core
// again) and `{type: 'unlock'}` (the other tabs unlock as `markUnlocked` does, without telling
// on).

import { getCurrentScope, onScopeDispose, reactive, watch } from 'vue'
import {
  API_VERSION,
  getAuthState,
  onLocked,
  postActivity,
  postLock,
  type AuthState,
  type DeviceInfo,
} from './api'
import { session } from './session'
import { touchPrimary } from './touch'

export const lockState = reactive({
  /** The page shows the lock screen; nothing of the workspace is kept. */
  locked: false,
  /** How long without use locks the device, in seconds (the auth state's). */
  lockAfterSecs: 300,
  /** This browser as the core knows it; `null` when not signed in. */
  device: null as DeviceInfo | null,
  /**
   * Set on unlocking: the conversation open before may be gone by now. Whoever tells the user
   * so sets it back to `false`.
   */
  returnedFromLock: false,
})

/** The BroadcastChannel the tabs of this address share. */
export const CHANNEL = 'alweice-lock'
/** What a tab tells the others. */
export type LockMessage = { type: 'activity'; at: number } | { type: 'lock' } | { type: 'unlock' }

/** What counts as use, heard on `window` (capture, passive). */
const ACTIONS = ['keydown', 'pointerdown', 'wheel', 'touchstart', 'touchmove'] as const
/** Coming back to the page: the lock is checked at once. */
const RETURNS = ['pageshow', 'focus', 'online'] as const
/** How often the lock is checked. */
const TICK_MS = 1000
/** The longest time between two reports of use, in seconds. */
const MAX_REPORT_SECS = 15
/** After a system dialog closes, going to the background still does not count as leaving. */
const DIALOG_GRACE_MS = 1000

let lastAction = Date.now()
let lastReport = -Infinity
let trailing: ReturnType<typeof setTimeout> | undefined
let channel: BroadcastChannel | null = null
let dialogs = 0
let dialogEndedAt = -Infinity
// Locked as a phone went to the background: `POST /api/lock` is sent again on coming back, in
// case the one sent then did not arrive.
let lockAgainOnReturn = false
// Whether the core is known to hold the lock shown: it said so (a 423, 4423, `locked: true`), or
// took this page's `POST /api/lock`. Until then the core saying "not locked" does not unlock the
// page (a lock request lost on the way must not undo the lock): the request is sent again.
let coreHasLock = false
// Bumped on every lock and unlock: an answer to `POST /api/lock` for an earlier lock is dropped.
let lockGeneration = 0

/** Signed in and not locked: use counts and the clock runs. */
function active(): boolean {
  return session.signedIn && !lockState.locked
}

/** The page's own lock: no use for `lockAfterSecs`. Checked every second and on coming back. */
function check(): void {
  if (active() && Date.now() - lastAction >= lockState.lockAfterSecs * 1000) {
    lockHere({ tell: true, keepalive: false })
  }
}

const beforeLock = new Set<() => void>()

/**
 * Calls `fn` when this page is about to lock by itself, before the core is told: the last moment
 * its requests are answered. Only what `fn` sends before it returns goes out first. Not called for
 * a lock the core reported, which refuses requests already. Returns how to stop.
 */
export function onBeforeLock(fn: () => void): () => void {
  beforeLock.add(fn)
  return () => beforeLock.delete(fn)
}

/**
 * Locks the page. `tell`: the lock is this page's own, so the core (`POST /api/lock`) and the
 * other tabs are told.
 */
function lockHere({ tell, keepalive }: { tell: boolean; keepalive: boolean }): void {
  if (lockState.locked) return
  if (tell) {
    for (const fn of [...beforeLock]) {
      try {
        fn()
      } catch (e) {
        // The page locks whatever happens.
        console.error(e)
      }
    }
  }
  lockState.locked = true
  lockGeneration++
  coreHasLock = false
  clearTimeout(trailing)
  trailing = undefined
  if (!tell) return
  tellCore(keepalive)
  post({ type: 'lock' })
}

/** Sends `POST /api/lock`; once the core took it, it holds the lock shown. */
function tellCore(keepalive: boolean): void {
  const mine = lockGeneration
  void postLock({ keepalive }).then((took) => {
    if (took && mine === lockGeneration && lockState.locked) coreHasLock = true
  })
}

/** Takes the lock screen away; the clock starts again from now. */
function unlockHere(): void {
  if (!lockState.locked) return
  lockState.locked = false
  lockGeneration++
  coreHasLock = false
  lockState.returnedFromLock = true
  lockAgainOnReturn = false
  lastAction = Date.now()
  lastReport = -Infinity
}

/** The core said this device is locked (a 423, the events' 4423): lock without telling it back. */
export function lockedByCore(): void {
  lockHere({ tell: false, keepalive: false })
  coreHasLock = true
}
onLocked(lockedByCore)

/** Locks now (the sidebar's Lock now), the core and every tab of this address too. */
export function lockNow(): void {
  if (!session.signedIn) return
  lockHere({ tell: true, keepalive: true })
}

/**
 * Writes an answer of `GET /api/auth/state` into `session` and `lockState`. `false`, with nothing
 * written, when it is for another API version. A device the core says is locked locks the page; one
 * it says is not unlocks it, unless the lock is this page's own and the core never took it (sent
 * again instead) and this is not the read after unlocking (`unlocking`). Signing in or a first
 * answer of not locked starts the clock.
 */
export function applyAuthState(state: AuthState, { unlocking = false } = {}): boolean {
  if (state.api !== API_VERSION) return false
  const wasActive = active()
  const wasSignedIn = session.signedIn
  session.passwordSet = state.passwordSet
  session.signedIn = state.signedIn
  if (typeof state.lockAfterSecs === 'number' && state.lockAfterSecs > 0) {
    lockState.lockAfterSecs = state.lockAfterSecs
  }
  lockState.device = state.device ?? null
  // A new sign-in, or none, starts from no lock (a lock is the sign-in's).
  if (!wasSignedIn || !state.signedIn) {
    lockState.locked = false
    lockState.returnedFromLock = false
    lockAgainOnReturn = false
    coreHasLock = false
  }
  if (state.signedIn && state.locked === true) lockedByCore()
  // Not locked in the core, but this page's own lock never reached it: told again, still locked.
  else if (state.signedIn && lockState.locked && !coreHasLock && !unlocking) tellCore(false)
  else if (state.signedIn) unlockHere()
  if (!wasActive && active()) lastAction = Date.now()
  return true
}

/**
 * Reads the auth state again after unlocking, quietly: `false` when the core cannot be reached
 * (nothing changes then).
 */
async function readAfterUnlock(): Promise<boolean> {
  let state: AuthState
  try {
    state = await getAuthState({ quiet: true })
  } catch {
    return false
  }
  if (!applyAuthState(state, { unlocking: true })) session.phase = 'mismatch'
  return true
}

/**
 * The lock screen's look at the core while locked, quietly: `false` when it cannot be reached.
 * Signed out meanwhile: /login says so. Unlocked meanwhile (elsewhere): unlocked here too, the
 * other tabs told, as `markUnlocked` does.
 */
export async function checkWhileLocked(): Promise<boolean> {
  let state: AuthState
  try {
    state = await getAuthState({ quiet: true })
  } catch {
    return false
  }
  const wasLocked = lockState.locked
  if (state.api === API_VERSION && !state.signedIn && session.signedIn) {
    session.signedOutNotice = 'signedOut'
  }
  if (!applyAuthState(state)) {
    session.phase = 'mismatch'
    return true
  }
  if (wasLocked && session.signedIn && !lockState.locked) post({ type: 'unlock' })
  return true
}

/**
 * After unlocking (the password or a passkey): reads the auth state again quietly, tells the
 * other tabs, and takes the lock screen away.
 */
export async function markUnlocked(): Promise<void> {
  await unlocked(true)
}

async function unlocked(tellTabs: boolean): Promise<void> {
  await readAfterUnlock()
  if (tellTabs) post({ type: 'unlock' })
  if (session.signedIn) unlockHere()
}

/**
 * Runs `fn`, a system dialog (a passkey's, say), during which and for a second after which the
 * page going to the background does not count as leaving it.
 */
export async function withSystemDialog<T>(fn: () => Promise<T>): Promise<T> {
  dialogs++
  try {
    return await fn()
  } finally {
    dialogs--
    dialogEndedAt = Date.now()
  }
}

function inSystemDialog(): boolean {
  return dialogs > 0 || Date.now() - dialogEndedAt <= DIALOG_GRACE_MS
}

/** A use of the page. */
function used(): void {
  // A use after the machine slept past the limit is too late: the page locks instead.
  check()
  if (!active()) return
  lastAction = Date.now()
  post({ type: 'activity', at: lastAction })
  report()
}

function reportGapMs(): number {
  return Math.min(MAX_REPORT_SECS, lockState.lockAfterSecs / 20) * 1000
}

/** Reports use now, or once the gap since the last report is over. */
function report(): void {
  if (trailing !== undefined) return
  const wait = lastReport + reportGapMs() - Date.now()
  if (wait <= 0) {
    sendReport()
    return
  }
  trailing = setTimeout(() => {
    trailing = undefined
    if (active()) sendReport()
  }, wait)
}

function sendReport(): void {
  lastReport = Date.now()
  void postActivity()
}

function hidden(): void {
  if (!active() || !touchPrimary() || inSystemDialog()) return
  lockAgainOnReturn = true
  lockHere({ tell: true, keepalive: true })
}

function shown(): void {
  if (lockAgainOnReturn && lockState.locked) {
    lockAgainOnReturn = false
    tellCore(false)
  }
  check()
}

function post(message: LockMessage): void {
  channel?.postMessage(message)
}

function received(message: LockMessage): void {
  switch (message?.type) {
    case 'activity':
      if (active() && typeof message.at === 'number' && message.at > lastAction) {
        lastAction = message.at
      }
      return
    case 'lock':
      if (session.signedIn) lockHere({ tell: false, keepalive: false })
      return
    case 'unlock':
      if (lockState.locked) void unlocked(false)
      return
  }
}

/** Forgets the lock state, as a page that was just loaded (tests). */
export function resetLock(): void {
  lockState.locked = false
  lockState.lockAfterSecs = 300
  lockState.device = null
  lockState.returnedFromLock = false
  lastAction = Date.now()
  lastReport = -Infinity
  clearTimeout(trailing)
  trailing = undefined
  dialogs = 0
  dialogEndedAt = -Infinity
  lockAgainOnReturn = false
  coreHasLock = false
  lockGeneration++
}

/**
 * Listens for use, the clock, the page going away and coming back, and the other tabs. Stops when
 * the effect scope it was started in ends; App starts it once.
 */
export function startLockWatch(): void {
  lastAction = Date.now()
  const onUse = () => used()
  const onReturn = () => check()
  const onVisibility = () => (document.visibilityState === 'hidden' ? hidden() : shown())
  for (const type of ACTIONS) {
    window.addEventListener(type, onUse, { capture: true, passive: true })
  }
  for (const type of RETURNS) window.addEventListener(type, onReturn)
  document.addEventListener('visibilitychange', onVisibility)
  const tick = setInterval(check, TICK_MS)
  const mine = typeof BroadcastChannel === 'function' ? new BroadcastChannel(CHANNEL) : null
  channel = mine
  if (mine) mine.onmessage = (e: MessageEvent) => received(e.data as LockMessage)
  // Signed out (also while locked): nothing is locked any more.
  const stopWatch = watch(
    () => session.signedIn,
    (signedIn) => {
      if (signedIn) return
      lockState.locked = false
      lockState.returnedFromLock = false
      lockAgainOnReturn = false
    },
    { flush: 'sync' },
  )
  if (getCurrentScope()) {
    onScopeDispose(() => {
      for (const type of ACTIONS) window.removeEventListener(type, onUse, { capture: true })
      for (const type of RETURNS) window.removeEventListener(type, onReturn)
      document.removeEventListener('visibilitychange', onVisibility)
      clearInterval(tick)
      clearTimeout(trailing)
      trailing = undefined
      stopWatch()
      mine?.close()
      if (channel === mine) channel = null
    })
  }
}
