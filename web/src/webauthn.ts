// The browser's own window (a fingerprint, a face, a PIN) may put the page in the background on a
// phone: `withSystemDialog` keeps that from locking the page.
import type {
  AssertionCredential,
  RegisterCredential,
  RegisterOptions,
  UnlockOptions,
} from './api'
import { fromBase64url, toBase64url } from './base64url'
import { withSystemDialog } from './lock'

interface Created {
  id: string
  rawId: ArrayBuffer
  response: { clientDataJSON: ArrayBuffer; attestationObject: ArrayBuffer }
}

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

function nothing(): Error {
  return new Error('the browser gave no credential')
}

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
