import { API_VERSION, getAuthState, Unreachable } from './api'
import { session } from './session'

/**
 * Asks the core for the sign-in state. `quiet` keeps the current screen up while asking (after
 * signing in); otherwise the app shows "Loading…".
 */
export async function loadState(quiet = false): Promise<void> {
  if (!quiet) session.phase = 'loading'
  try {
    const state = await getAuthState()
    if (state.api !== API_VERSION) {
      session.phase = 'mismatch'
      return
    }
    session.passwordSet = state.passwordSet
    session.signedIn = state.signedIn
    session.phase = 'ready'
  } catch (e) {
    // Unreachable has already set the phase; any other answer means this is not a core we know.
    if (!(e instanceof Unreachable)) session.phase = 'unreachable'
  }
}
