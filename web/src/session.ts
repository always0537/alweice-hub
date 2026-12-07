import { reactive } from 'vue'

export type Phase = 'loading' | 'ready' | 'unreachable' | 'mismatch'

export const session = reactive({
  phase: 'loading' as Phase,
  passwordSet: false,
  signedIn: false,
  /** Show "Signed out. Please sign in again." on /login (only after a 401). */
  signedOutNotice: false,
})

export function resetSession() {
  session.phase = 'loading'
  session.passwordSet = false
  session.signedIn = false
  session.signedOutNotice = false
}
