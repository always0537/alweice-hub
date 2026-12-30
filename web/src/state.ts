import { type AuthState, getAuthState, Unreachable } from './api'
import { applyAuthState } from './lock'
import { session } from './session'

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
    if (!(e instanceof Unreachable)) session.phase = 'unreachable'
  }
}

export function resumeState(state: AuthState): void {
  if (session.phase !== 'unreachable') return
  session.phase = applyAuthState(state) ? 'ready' : 'mismatch'
}
