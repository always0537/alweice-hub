import { reactive } from 'vue'

/** `proxySignIn`: a sign-in proxy in front of the core wants the browser to sign in again. */
export type Phase = 'loading' | 'ready' | 'unreachable' | 'mismatch' | 'proxySignIn'

/** Why the app was signed out, for what /login says. */
export type SignedOutNotice = null | 'signedOut' | 'tooManyAttempts'

export const session = reactive({
  phase: 'loading' as Phase,
  passwordSet: false,
  signedIn: false,
  /**
   * What /login says about how the sign-in ended: "Signed out. Please sign in again." after a 401,
   * "Too many wrong passwords. You've been signed out." after the lock screen's fifth wrong
   * password; nothing (`null`) otherwise.
   */
  signedOutNotice: null as SignedOutNotice,
})

export function resetSession() {
  session.phase = 'loading'
  session.passwordSet = false
  session.signedIn = false
  session.signedOutNotice = null
}
