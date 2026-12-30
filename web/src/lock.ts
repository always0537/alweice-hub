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
  locked: false,
  lockAfterSecs: 300,
  device: null as DeviceInfo | null,
  returnedFromLock: false,
})

export const CHANNEL = 'alweice-lock'
export type LockMessage = { type: 'activity'; at: number } | { type: 'lock' } | { type: 'unlock' }

/** Not `scroll`, which a new message causes too, nor messages from the frame of an agent's page. */
const ACTIONS = ['keydown', 'pointerdown', 'wheel', 'touchstart', 'touchmove'] as const
const RETURNS = ['pageshow', 'focus', 'online'] as const
const TICK_MS = 1000
const MAX_REPORT_SECS = 15
const DIALOG_GRACE_MS = 1000

let lastAction = Date.now()
let lastReport = -Infinity
let trailing: ReturnType<typeof setTimeout> | undefined
let channel: BroadcastChannel | null = null
let dialogs = 0
let dialogEndedAt = -Infinity
let lockAgainOnReturn = false
let coreHasLock = false
let lockGeneration = 0

function active(): boolean {
  return session.signedIn && !lockState.locked
}

/** By the clock, never a timer's count, which is wrong after the machine slept. */
function check(): void {
  if (active() && Date.now() - lastAction >= lockState.lockAfterSecs * 1000) {
    lockHere({ tell: true, keepalive: false })
  }
}

const beforeLock = new Set<() => void>()

export function onBeforeLock(fn: () => void): () => void {
  beforeLock.add(fn)
  return () => beforeLock.delete(fn)
}

function lockHere({ tell, keepalive }: { tell: boolean; keepalive: boolean }): void {
  if (lockState.locked) return
  if (tell) {
    for (const fn of [...beforeLock]) {
      try {
        fn()
      } catch (e) {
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

function tellCore(keepalive: boolean): void {
  const mine = lockGeneration
  void postLock({ keepalive }).then((took) => {
    if (took && mine === lockGeneration && lockState.locked) coreHasLock = true
  })
}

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

export function lockedByCore(): void {
  lockHere({ tell: false, keepalive: false })
  coreHasLock = true
}
onLocked(lockedByCore)

export function lockNow(): void {
  if (!session.signedIn) return
  lockHere({ tell: true, keepalive: true })
}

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
  if (!wasSignedIn || !state.signedIn) {
    lockState.locked = false
    lockState.returnedFromLock = false
    lockAgainOnReturn = false
    coreHasLock = false
  }
  if (state.signedIn && state.locked === true) lockedByCore()
  else if (state.signedIn && lockState.locked && !coreHasLock && !unlocking) tellCore(false)
  else if (state.signedIn) unlockHere()
  if (!wasActive && active()) lastAction = Date.now()
  return true
}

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

export async function markUnlocked(): Promise<void> {
  await unlocked(true)
}

async function unlocked(tellTabs: boolean): Promise<void> {
  await readAfterUnlock()
  if (tellTabs) post({ type: 'unlock' })
  if (session.signedIn) unlockHere()
}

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

function used(): void {
  check()
  if (!active()) return
  lastAction = Date.now()
  post({ type: 'activity', at: lastAction })
  report()
}

function reportGapMs(): number {
  return Math.min(MAX_REPORT_SECS, lockState.lockAfterSecs / 20) * 1000
}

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
