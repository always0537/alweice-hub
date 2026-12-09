// Signing out, from wherever the Sign out button is.
import type { Router } from 'vue-router'
import { logout } from './api'
import { session } from './session'

/** Signs out and goes to /login, without the "Signed out" notice (the user asked for it). */
export async function signOut(router: Router): Promise<void> {
  try {
    await logout()
    session.signedIn = false
    session.signedOutNotice = false
    await router.replace('/login')
  } catch {
    // A 401 has already sent the app to /login, and "Can't reach" is already on screen.
  }
}
