// webauthn.ts (PRD-27): base64url, and what goes to `navigator.credentials` and comes back from it.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { fromBase64url, toBase64url } from '../src/base64url'
import { createCredential, getAssertion } from '../src/webauthn'
import {
  ASSERTED,
  ASSERTED_JSON,
  cancelled,
  createAnswers,
  CREATED,
  CREATED_JSON,
  credentials,
  getAnswers,
  REGISTER_OPTIONS,
  UNLOCK_OPTIONS,
  useFakeCredentials,
} from './credentials'

// Whether the browser was asked inside `withSystemDialog`, which is otherwise lock.ts' own.
const dialog = vi.hoisted(() => ({ open: false, calls: 0 }))
vi.mock('../src/lock', async (original) => {
  const real = await original<typeof import('../src/lock')>()
  return {
    ...real,
    withSystemDialog: async <T>(fn: () => Promise<T>): Promise<T> => {
      dialog.calls++
      dialog.open = true
      try {
        return await real.withSystemDialog(fn)
      } finally {
        dialog.open = false
      }
    },
  }
})

useFakeCredentials()

beforeEach(() => {
  dialog.calls = 0
  dialog.open = false
})

const asBytes = (b: BufferSource) =>
  Array.from(ArrayBuffer.isView(b) ? new Uint8Array(b.buffer, b.byteOffset, b.byteLength) : new Uint8Array(b))

describe('webauthn', () => {
  it('base64url round trips', () => {
    for (let n = 0; n <= 9; n++) {
      const bytes = new Uint8Array(n).map((_, i) => (i * 97 + 251) & 0xff)
      const text = toBase64url(bytes)
      expect(text).not.toContain('=')
      expect(Array.from(fromBase64url(text))).toEqual(Array.from(bytes))
    }
    // `-` and `_` stand for `+` and `/`; the lengths are not multiples of 3.
    expect(toBase64url(new Uint8Array([0xfb, 0xff]))).toBe('-_8')
    expect(Array.from(fromBase64url('-_8'))).toEqual([0xfb, 0xff])
    expect(toBase64url(new Uint8Array([0xfa, 0xfb, 0xfc, 0xfd]).buffer)).toBe('-vv8_Q')
    // A view into a larger buffer is read as the view.
    const big = new Uint8Array([9, 1, 2, 3, 9])
    expect(toBase64url(big.subarray(1, 4))).toBe('AQID')
    // Padding, when sent anyway, is fine.
    expect(Array.from(fromBase64url('AQ=='))).toEqual([1])
  })

  it('creates a passkey', async () => {
    let insideDialog = false
    credentials.create.mockImplementationOnce(async () => {
      insideDialog = dialog.open
      return CREATED
    })
    const body = await createCredential(REGISTER_OPTIONS)
    expect(insideDialog).toBe(true)
    expect(credentials.create).toHaveBeenCalledTimes(1)
    const { publicKey } = credentials.create.mock.calls[0]![0] as { publicKey: PublicKeyCredentialCreationOptions }
    // The bytes the browser wants...
    expect(asBytes(publicKey.challenge)).toEqual(Array.from(new TextEncoder().encode('challenge')))
    expect(asBytes(publicKey.user.id)).toEqual(Array.from(new TextEncoder().encode('D1')))
    // ...and the rest as the core sent it.
    expect(publicKey.rp).toEqual(REGISTER_OPTIONS.rp)
    expect(publicKey.user.name).toBe('Alweice Hub (Chrome on Windows)')
    expect(publicKey.user.displayName).toBe('Alweice Hub (Chrome on Windows)')
    expect(publicKey.pubKeyCredParams).toEqual(REGISTER_OPTIONS.pubKeyCredParams)
    expect(publicKey.authenticatorSelection).toEqual(REGISTER_OPTIONS.authenticatorSelection)
    expect(publicKey.attestation).toBe('none')
    expect(publicKey.timeout).toBe(120000)
    expect(body).toEqual({ credential: CREATED_JSON })
  })

  it('gets an assertion', async () => {
    const body = await getAssertion(UNLOCK_OPTIONS)
    expect(dialog.calls).toBe(1)
    const { publicKey } = credentials.get.mock.calls[0]![0] as { publicKey: PublicKeyCredentialRequestOptions }
    expect(asBytes(publicKey.challenge)).toEqual(Array.from(new TextEncoder().encode('unlock')))
    expect(publicKey.allowCredentials).toHaveLength(1)
    expect(publicKey.allowCredentials![0]!.type).toBe('public-key')
    expect(asBytes(publicKey.allowCredentials![0]!.id)).toEqual([1, 2, 3])
    expect(publicKey.rpId).toBe('localhost')
    expect(publicKey.userVerification).toBe('required')
    expect(publicKey.timeout).toBe(120000)
    expect(body).toEqual({ credential: ASSERTED_JSON })

    // No user handle: sent as null.
    getAnswers({ ...ASSERTED, response: { ...ASSERTED.response, userHandle: null } })
    const without = await getAssertion(UNLOCK_OPTIONS)
    expect(without.credential.response.userHandle).toBeNull()
  })

  it('a cancelled prompt rejects', async () => {
    createAnswers({ reject: cancelled() })
    await expect(createCredential(REGISTER_OPTIONS)).rejects.toThrow(DOMException)
    expect(dialog.calls).toBe(1)
    getAnswers({ reject: cancelled() })
    await expect(getAssertion(UNLOCK_OPTIONS)).rejects.toThrow(DOMException)
    expect(dialog.calls).toBe(2)
    expect(dialog.open).toBe(false)
    // Nothing answered at all rejects too.
    createAnswers(null)
    await expect(createCredential(REGISTER_OPTIONS)).rejects.toThrow()
  })
})
