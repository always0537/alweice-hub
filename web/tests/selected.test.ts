// The conversation on the address, as the app, the sidebar and the usage panel read it.
import { describe, expect, it } from 'vitest'
import { selectedMachine, selectedSessionId } from '../src/selected'

describe('selected conversation', () => {
  it('the conversation on the address', () => {
    expect(selectedSessionId({ path: '/sessions/abc', params: { id: 'abc' } })).toBe('abc')
    for (const path of ['/', '/agents', '/new', '/login']) {
      expect(selectedSessionId({ path, params: {} }), path).toBeNull()
    }
  })

  it("another machine's conversation, and the machine (PRD-33)", () => {
    const remote = { path: '/m/a/sessions/abc', params: { machine: 'a', id: 'abc' } }
    expect(selectedSessionId(remote)).toBe('abc')
    expect(selectedMachine(remote)).toBe('a')
    expect(selectedMachine({ path: '/sessions/abc', params: { id: 'abc' } })).toBe('local')
    expect(selectedMachine({ path: '/', params: {} })).toBe('local')
    expect(selectedSessionId({ path: '/m/a', params: { machine: 'a' } })).toBeNull()
  })
})
