// When nothing answers (PRD-40): the Hub cannot be reached, or another machine cannot. What is
// unsaved waits. A machine coming back says so itself (`machine.state`); for everything else the
// Hub's sign-in state is read every 5 seconds, once for the whole page, and an answer sets every
// file that waits going again.
import { type AuthState, getAuthState, Unreachable } from '../../api'
import { lockState } from '../../lock'
import { session } from '../../session'
import { resumeState } from '../../state'
import { codeOf } from './api'
import { recover } from './disk'
import { entries, type Entry, isKept, refresh } from './entry'
import { hub, reachOf } from './reach'

const POLL_MS = 5000

let poll: ReturnType<typeof setInterval> | undefined
let asking: Promise<AuthState | null> | null = null

/** The Hub's sign-in state; `null` when it does not answer. Asked once for all who ask at once. */
function askHub(): Promise<AuthState | null> {
  asking ??= getAuthState({ quiet: true })
    .catch(() => null)
    .finally(() => (asking = null))
  return asking
}

const refreshAll = () => {
  for (const e of [...entries.values()]) refresh(e)
}
const recoverAll = () => {
  for (const e of [...entries.values()]) recover(e)
}

/** Reads the state every 5 seconds for as long as something waits that nothing else ends. */
export function tunePoll(): void {
  const waits = () =>
    hub.down ||
    hub.held ||
    session.phase === 'unreachable' ||
    [...entries.values()].some((e) => e.away !== null && reachOf(e.machine) === 'ok')
  if (lockState.locked || entries.size === 0 || !waits()) {
    clearInterval(poll)
    poll = undefined
    return
  }
  poll ??= setInterval(async () => {
    const state = await askHub()
    if (poll === undefined) return
    if (state === null) setHubDown(true)
    else hubAnswered(state)
  }, POLL_MS)
}

/** The Hub answers. Locked there, or signed out: it takes no saves, so they go on waiting. */
function hubAnswered(state: AuthState): void {
  hub.held = !state.signedIn || state.locked === true
  setHubDown(false)
  resumeState(state)
  if (!hub.held) recoverAll()
  tunePoll()
}

export function setHubDown(down: boolean): void {
  hub.down = down
  refreshAll()
  tunePoll()
}

/** The Hub refused as locked or signed out. Mostly the page is too by now; if not, the poll finds
 *  out when it takes requests again. */
export function holdBack(): void {
  hub.held = true
  tunePoll()
}

/** The page can ask again (unlocked, or loaded again after "Can't reach"). */
export function hubBack(): void {
  hub.held = false
  setHubDown(false)
  recoverAll()
  tunePoll()
}

/**
 * Whether `error` says that the request got no answer from the file's machine: then what is in
 * the way is noted, and the file waits. A request through the Hub that got none does not say
 * which of the two is away; the Hub is asked.
 */
export async function wasLost(e: Entry, error: unknown): Promise<boolean> {
  const code = codeOf(error)
  if (error instanceof Unreachable) {
    setHubDown(true)
  } else if (code === 'MACHINE_INCOMPATIBLE') {
    e.away = 'incompatible'
  } else if (code === 'MACHINE_OFFLINE') {
    e.away = 'offline'
  } else if (code === 'MACHINE_UNREACHABLE') {
    if ((await askHub()) === null) setHubDown(true)
    else e.away = 'offline'
  } else {
    return false
  }
  if (isKept(e)) refresh(e)
  tunePoll()
  return true
}

export function answered(e: Entry): void {
  if (e.away === null) return
  e.away = null
  tunePoll()
}

/** As a page that was just loaded (tests). */
export function resetAway(): void {
  clearInterval(poll)
  poll = undefined
  asking = null
  hub.down = false
  hub.held = false
}
