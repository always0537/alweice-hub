import type { Router } from 'vue-router'
import { logout } from './api'
import { session } from './session'

export async function signOut(router: Router): Promise<void> {
  try {
    await logout()
    session.signedIn = false
    session.signedOutNotice = null
    await router.replace('/login')
  } catch {
  }
}
