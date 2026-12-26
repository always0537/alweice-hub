// Setting up fingerprint unlock (a passkey) for this device, from the prompt after signing in or
// from This device of Settings: options from the core (with the password, or without it right after
// signing in), the browser's window (`webauthn.createCredential`), then the passkey to the core.
// Once saved, the auth state is read again quietly, so `lockState.device.passkey` is true.
import { ApiError, getAuthState, registerOptions, registerPasskey } from './api'
import { applyAuthState } from './lock'
import { session } from './session'
import { texts } from './texts'
import { createCredential } from './webauthn'

/**
 * How a setup ended: `done`; `needsPassword` (more than a minute after signing in, without the
 * password); `failed` with what to show (the core's words, or `passkeySetupFailed` when the
 * browser's window was cancelled or failed; `code` is the core's, empty for the browser);
 * `handled` when the app already shows what happened (the core can't be reached, signed out).
 */
export type SetupOutcome =
  | { kind: 'done' }
  | { kind: 'needsPassword' }
  | { kind: 'failed'; message: string; code: string }
  | { kind: 'handled' }

/** Sets up a passkey for this device; `password` when the user gave it. */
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
    // Signed out after too many wrong passwords: the app is on /login, saying why.
    if (e.code === 'UNLOCK_SIGNED_OUT' || !session.signedIn) return { kind: 'handled' }
    return { kind: 'failed', message: e.message, code: e.code }
  }
  await readDeviceAgain()
  return { kind: 'done' }
}

/**
 * Reads the auth state again, quietly: a core that can't be reached changes nothing, and any
 * other failure (a 401) was already handled by `request`.
 */
async function readDeviceAgain(): Promise<void> {
  try {
    const state = await getAuthState({ quiet: true })
    if (!applyAuthState(state)) session.phase = 'mismatch'
  } catch {
    // Nothing more to do: the passkey is saved either way.
  }
}
