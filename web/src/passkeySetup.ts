import { ApiError, getAuthState, registerOptions, registerPasskey } from './api'
import { applyAuthState } from './lock'
import { session } from './session'
import { texts } from './texts'
import { createCredential } from './webauthn'

export type SetupOutcome =
  | { kind: 'done' }
  | { kind: 'needsPassword' }
  | { kind: 'failed'; message: string; code: string }
  | { kind: 'handled' }

export async function setUpPasskey(password?: string): Promise<SetupOutcome> {
  try {
    const options = await registerOptions(password)
    let body
    try {
      body = await createCredential(options)
    } catch {
      return { kind: 'failed', message: texts.passkeySetupFailed, code: '' }
    }
    await registerPasskey(body)
  } catch (e) {
    if (!(e instanceof ApiError)) return { kind: 'handled' }
    if (e.code === 'PASSWORD_REQUIRED') return { kind: 'needsPassword' }
    if (e.code === 'UNLOCK_SIGNED_OUT' || !session.signedIn) return { kind: 'handled' }
    return { kind: 'failed', message: e.message, code: e.code }
  }
  await readDeviceAgain()
  return { kind: 'done' }
}

async function readDeviceAgain(): Promise<void> {
  try {
    const state = await getAuthState({ quiet: true })
    if (!applyAuthState(state)) session.phase = 'mismatch'
  } catch {
  }
}
