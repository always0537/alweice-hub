import { type AuthState, getAuthState, Unreachable } from './api'
import { applyAuthState } from './lock'
import { session } from './session'

/**
 * Asks the core for the sign-in state (and this device's lock, into `lockState`). `quiet` keeps
 * the current screen up while asking (after signing in); otherwise the app shows "Loading…".
 */
export async function loadState(quiet = false): Promise<void> {
  if (!quiet) session.phase = 'loading'
  try {
    const state = await getAuthState()
    if (!applyAuthState(state)) {
      session.phase = 'mismatch'
      return
    }
    session.phase = 'ready'
  } catch (e) {
    // Unreachable has already set the phase; any other answer means this is not a core we know.
    if (!(e instanceof Unreachable)) session.phase = 'unreachable'
  }
}

/**
 * The core answers again, with `state`: the app goes on from "Can't reach" to where it was. Not by
 * way of "Loading…" as `loadState` does, which would mount an editor kept open meanwhile again.
 */
export function resumeState(state: AuthState): void {
  if (session.phase !== 'unreachable') return
  session.phase = applyAuthState(state) ? 'ready' : 'mismatch'
}
