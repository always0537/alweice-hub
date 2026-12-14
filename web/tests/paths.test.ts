// The address and the notification tag of a conversation of any machine (PRD-34).
import { describe, expect, it } from 'vitest'
import { noticeTag, sessionPath } from '../src/paths'

describe('sessionPath', () => {
  it("is this machine's address or another machine's", () => {
    expect(sessionPath('local', 'S1')).toBe('/sessions/S1')
    expect(sessionPath('a', 'S1')).toBe('/m/a/sessions/S1')
  })

  it('encodes both parts', () => {
    expect(sessionPath('a b', 'S/1')).toBe('/m/a%20b/sessions/S%2F1')
    expect(sessionPath('local', 'S/1')).toBe('/sessions/S%2F1')
  })
})

describe('noticeTag', () => {
  it("is this machine's tag or another machine's, not encoded", () => {
    expect(noticeTag('local', 'S1')).toBe('session-S1')
    expect(noticeTag('a', 'S1')).toBe('session-a:S1')
    expect(noticeTag('a b', 'S/1')).toBe('session-a b:S/1')
  })
})
