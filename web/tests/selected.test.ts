// The conversation on the address, as the app, the sidebar and the usage panel read it.
import { describe, expect, it } from 'vitest'
import { selectedSessionId } from '../src/selected'

describe('selected conversation', () => {
  it('the conversation on the address', () => {
    expect(selectedSessionId({ path: '/sessions/abc', params: { id: 'abc' } })).toBe('abc')
    for (const path of ['/', '/agents', '/new', '/login']) {
      expect(selectedSessionId({ path, params: {} }), path).toBeNull()
    }
  })
})
