// The browser's passkeys (WebAuthn, PRD-27): what the core sends goes into
// `navigator.credentials.create` / `get`, and what they answer goes back to the core. The core
// sends and takes the binary fields as base64url without padding; the browser wants bytes. Only
// the fields used are read from what the browser answers (no `instanceof PublicKeyCredential`).
// The browser's own window (a fingerprint, a face, a PIN) may put the page in the background on a
// phone: both calls run in `withSystemDialog`, so that does not lock the page (decision 16).
import type {
  AssertionCredential,
  RegisterCredential,
  RegisterOptions,
  UnlockOptions,
} from './api'
import { withSystemDialog } from './lock'

/** Bytes as base64url, without `=`. */
export function toBase64url(bytes: ArrayBuffer | Uint8Array): string {
  const view = ArrayBuffer.isView(bytes)
    ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)
    : new Uint8Array(bytes)
  let binary = ''
  for (const b of view) binary += String.fromCharCode(b)
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

/** base64url (with or without `=`) as bytes. */
export function fromBase64url(text: string): Uint8Array<ArrayBuffer> {
  const base64 = text.replace(/-/g, '+').replace(/_/g, '/').replace(/=+$/, '')
  const binary = atob(base64 + '='.repeat((4 - (base64.length % 4)) % 4))
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
}

/** What `create` answers, as far as it is read here. */
interface Created {
  id: string
  rawId: ArrayBuffer
  response: { clientDataJSON: ArrayBuffer; attestationObject: ArrayBuffer }
}

/** What `get` answers, as far as it is read here. */
interface Asserted {
  id: string
  rawId: ArrayBuffer
  response: {
    clientDataJSON: ArrayBuffer
    authenticatorData: ArrayBuffer
    signature: ArrayBuffer
    userHandle: ArrayBuffer | null
  }
}

/** The browser answered nothing (it never should for these options). */
function nothing(): Error {
  return new Error('the browser gave no credential')
}

/**
 * I7: makes a passkey with the options from `POST /api/passkey/register/options`; answers the
 * body for `POST /api/passkey/register`. Rejects when the browser's window is cancelled, times
 * out or fails.
 */
export async function createCredential(
  publicKey: RegisterOptions,
): Promise<{ credential: RegisterCredential }> {
  const options: PublicKeyCredentialCreationOptions = {
    ...publicKey,
    challenge: fromBase64url(publicKey.challenge),
    user: { ...publicKey.user, id: fromBase64url(publicKey.user.id) },
  }
  const made = (await withSystemDialog(() =>
    navigator.credentials.create({ publicKey: options }),
  )) as Created | null
  if (!made) throw nothing()
  return {
    credential: {
      id: made.id,
      rawId: toBase64url(made.rawId),
      type: 'public-key',
      response: {
        clientDataJSON: toBase64url(made.response.clientDataJSON),
        attestationObject: toBase64url(made.response.attestationObject),
      },
    },
  }
}

/**
 * I8: answers the challenge of `POST /api/unlock/passkey/options` with this device's passkey;
 * answers the body for `POST /api/unlock/passkey`. Rejects as `createCredential` does.
 */
export async function getAssertion(
  publicKey: UnlockOptions,
): Promise<{ credential: AssertionCredential }> {
  const options: PublicKeyCredentialRequestOptions = {
    ...publicKey,
    challenge: fromBase64url(publicKey.challenge),
    allowCredentials: publicKey.allowCredentials.map((c) => ({
      ...c,
      id: fromBase64url(c.id),
    })),
  }
  const got = (await withSystemDialog(() =>
    navigator.credentials.get({ publicKey: options }),
  )) as Asserted | null
  if (!got) throw nothing()
  const { userHandle } = got.response
  return {
    credential: {
      id: got.id,
      rawId: toBase64url(got.rawId),
      type: 'public-key',
      response: {
        clientDataJSON: toBase64url(got.response.clientDataJSON),
        authenticatorData: toBase64url(got.response.authenticatorData),
        signature: toBase64url(got.response.signature),
        userHandle: userHandle ? toBase64url(userHandle) : null,
      },
    },
  }
}
