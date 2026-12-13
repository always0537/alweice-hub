import { getAuthState, Unreachable } from './api'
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
