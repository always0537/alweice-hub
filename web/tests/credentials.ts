// A stand-in for the browser's passkeys: jsdom has no `navigator.credentials`. `useFakeCredentials`
// installs one per test whose `create` and `get` answer what the test queued (a credential, or a
// rejection as when the browser's window is cancelled) and record the options they were given.
import { afterEach, beforeEach, vi } from 'vitest'
import type { RegisterOptions, UnlockOptions } from '../src/api'

const bytes = (...b: number[]) => new Uint8Array(b).buffer

/** What a fake `create` answers by default; its base64url forms are in `CREATED_JSON`. */
export const CREATED = {
  id: 'AQID',
  type: 'public-key',
  rawId: bytes(1, 2, 3),
  response: { clientDataJSON: bytes(4, 5), attestationObject: bytes(250, 251, 252, 253) },
}
export const CREATED_JSON = {
  id: 'AQID',
  rawId: 'AQID',
  type: 'public-key',
  response: { clientDataJSON: 'BAU', attestationObject: '-vv8_Q' },
}

/** What a fake `get` answers by default; its base64url forms are in `ASSERTED_JSON`. */
export const ASSERTED = {
  id: 'AQID',
  type: 'public-key',
  rawId: bytes(1, 2, 3),
  response: {
    clientDataJSON: bytes(4, 5),
    authenticatorData: bytes(6),
    signature: bytes(255, 254),
    userHandle: bytes(9, 9, 9) as ArrayBuffer | null,
  },
}
export const ASSERTED_JSON = {
  id: 'AQID',
  rawId: 'AQID',
  type: 'public-key',
  response: {
    clientDataJSON: 'BAU',
    authenticatorData: 'Bg',
    signature: '__4',
    userHandle: 'CQkJ' as string | null,
  },
}

/** `POST /api/passkey/register/options`' `publicKey`, as the core sends it. */
export const REGISTER_OPTIONS: RegisterOptions = {
  challenge: 'Y2hhbGxlbmdl',
  rp: { id: 'localhost', name: 'Alweice Hub' },
  user: { id: 'RDE', name: 'Alweice Hub (Chrome on Windows)', displayName: 'Alweice Hub (Chrome on Windows)' },
  pubKeyCredParams: [
    { type: 'public-key', alg: -7 },
    { type: 'public-key', alg: -257 },
  ],
  authenticatorSelection: { residentKey: 'discouraged', userVerification: 'required' },
  attestation: 'none',
  timeout: 120000,
}

/** `POST /api/unlock/passkey/options`' `publicKey`, as the core sends it. */
export const UNLOCK_OPTIONS: UnlockOptions = {
  challenge: 'dW5sb2Nr',
  rpId: 'localhost',
  allowCredentials: [{ type: 'public-key', id: 'AQID' }],
  userVerification: 'required',
  timeout: 120000,
}

/** The browser refusing, as when its window is cancelled or times out. */
export const cancelled = () => new DOMException('The operation either timed out or was not allowed.', 'NotAllowedError')

type Outcome = unknown | { reject: unknown }

export const credentials = {
  create: vi.fn<(o: CredentialCreationOptions) => Promise<unknown>>(),
  get: vi.fn<(o: CredentialRequestOptions) => Promise<unknown>>(),
}

/** Makes the next calls of `create` (or `get`) answer `outcome`; the last one repeats. */
function queue(fn: typeof credentials.create | typeof credentials.get, outcomes: Outcome[]) {
  fn.mockReset()
  const left = [...outcomes]
  fn.mockImplementation(() => {
    const next = left.length > 1 ? left.shift() : left[0]
    if (next && typeof next === 'object' && 'reject' in next) return Promise.reject(next.reject)
    return Promise.resolve(next)
  })
}

export const createAnswers = (...outcomes: Outcome[]) => queue(credentials.create, outcomes)
export const getAnswers = (...outcomes: Outcome[]) => queue(credentials.get, outcomes)

/** Installs `navigator.credentials` around every test: `create` and `get` succeed by default. */
export function useFakeCredentials() {
  beforeEach(() => {
    createAnswers(CREATED)
    getAnswers(ASSERTED)
    Object.defineProperty(navigator, 'credentials', { value: credentials, configurable: true })
  })
  afterEach(() => {
    Reflect.deleteProperty(navigator, 'credentials')
  })
}
