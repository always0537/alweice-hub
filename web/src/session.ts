import { reactive } from 'vue'

export type Phase = 'loading' | 'ready' | 'unreachable' | 'mismatch' | 'proxySignIn'

export type SignedOutNotice = null | 'signedOut' | 'tooManyAttempts'

export const session = reactive({
  phase: 'loading' as Phase,
  passwordSet: false,
  signedIn: false,
  signedOutNotice: null as SignedOutNotice,
})

export function resetSession() {
  session.phase = 'loading'
  session.passwordSet = false
  session.signedIn = false
  session.signedOutNotice = null
}
