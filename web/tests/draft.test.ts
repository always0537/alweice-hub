// One draft per conversation in localStorage (PRD-37 decision 39), and the move of PRD-27's
// single sessionStorage draft into it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  clearAllDrafts,
  clearDraft,
  DRAFT_STORAGE_KEY,
  loadDraft,
  moveDraft,
  OLD_DRAFT_KEY,
  onDraftsNeeded,
  saveDraft,
  withoutSent,
} from '../src/draft'

const stored = () => localStorage.getItem(DRAFT_STORAGE_KEY)
const drafts = () => JSON.parse(stored() ?? 'null') as Record<string, string> | null

beforeEach(() => {
  localStorage.clear()
  sessionStorage.clear()
})
afterEach(() => {
  vi.restoreAllMocks()
})

it.each([
  ['go', 'go', ''],
  ['go', 'go and more', 'and more'],
  ['go', 'something else', 'something else'],
  ['go', '', ''],
  ['', 'typed after a picture', 'typed after a picture'],
])('sent %j, now %j: %j is left', (sent, now, left) => {
  expect(withoutSent(sent, now)).toBe(left)
})

describe('saving and loading', () => {
  it('keeps one draft per conversation and leaves it in storage when read', () => {
    saveDraft('local/S1', 'hi')
    expect(stored()).toBe('{"local/S1":"hi"}')
    saveDraft('m1/S2', 'yo')
    expect(drafts()).toEqual({ 'local/S1': 'hi', 'm1/S2': 'yo' })
    const before = stored()
    expect(loadDraft('local/S1')).toBe('hi')
    expect(stored()).toBe(before)
    expect(loadDraft('local/S9')).toBeNull()
  })

  it("moves one to another conversation, with what was typed just now", () => {
    saveDraft('local/S1', 'hi')
    saveDraft('local/S2', 'yo')
    const stop = onDraftsNeeded(() => saveDraft('local/S1', 'hi there'))
    moveDraft('local/S1', 'local/S3')
    expect(drafts()).toEqual({ 'local/S2': 'yo', 'local/S3': 'hi there' })
    stop()
    moveDraft('local/S1', 'local/S3')
    expect(drafts()).toEqual({ 'local/S2': 'yo', 'local/S3': 'hi there' })
  })

  it('forgets a draft saved empty or as only spaces, and the whole key with the last one', () => {
    saveDraft('local/S1', 'hi')
    saveDraft('local/S2', 'yo')
    saveDraft('local/S1', '')
    expect(drafts()).toEqual({ 'local/S2': 'yo' })
    saveDraft('local/S2', '  \n')
    expect(stored()).toBeNull()
  })

  it('removes the whole key when clearDraft takes the last one', () => {
    saveDraft('local/S1', 'hi')
    clearDraft('local/S1')
    expect(stored()).toBeNull()
  })
})

describe('clearing', () => {
  it('clearDraft forgets that conversation only', () => {
    saveDraft('local/S1', 'hi')
    saveDraft('m1/S2', 'yo')
    clearDraft('local/S1')
    expect(drafts()).toEqual({ 'm1/S2': 'yo' })
  })

  it('clearAllDrafts forgets every draft, the old one included', () => {
    saveDraft('local/S1', 'hi')
    sessionStorage.setItem(OLD_DRAFT_KEY, '{"session":"S2","text":"old"}')
    clearAllDrafts()
    expect(stored()).toBeNull()
    expect(sessionStorage.getItem(OLD_DRAFT_KEY)).toBeNull()
  })
})

describe('the old draft (PRD-27)', () => {
  it("moves this computer's draft in under local/<id>", () => {
    sessionStorage.setItem(OLD_DRAFT_KEY, '{"session":"S1","text":"old"}')
    expect(loadDraft('local/S1')).toBe('old')
    expect(drafts()).toEqual({ 'local/S1': 'old' })
    expect(sessionStorage.getItem(OLD_DRAFT_KEY)).toBeNull()
  })

  it("moves another machine's draft in under its own key", () => {
    sessionStorage.setItem(OLD_DRAFT_KEY, '{"session":"m1/S2","text":"x"}')
    saveDraft('local/S1', 'hi')
    expect(drafts()).toEqual({ 'm1/S2': 'x', 'local/S1': 'hi' })
    expect(sessionStorage.getItem(OLD_DRAFT_KEY)).toBeNull()
  })

  it('does not replace a newer draft of the same conversation', () => {
    localStorage.setItem(DRAFT_STORAGE_KEY, '{"local/S1":"new"}')
    sessionStorage.setItem(OLD_DRAFT_KEY, '{"session":"S1","text":"old"}')
    expect(loadDraft('local/S1')).toBe('new')
    expect(sessionStorage.getItem(OLD_DRAFT_KEY)).toBeNull()
  })

  it.each([
    ['not JSON', 'nope'],
    ['no text', '{"session":"S1"}'],
    ['no session', '{"text":"old"}'],
    ['text not a string', '{"session":"S1","text":3}'],
    ['text only spaces', '{"session":"S1","text":"  \\n"}'],
  ])('moves nothing when it is broken (%s), and still removes it', (_, raw) => {
    sessionStorage.setItem(OLD_DRAFT_KEY, raw)
    expect(loadDraft('local/S1')).toBeNull()
    expect(stored()).toBeNull()
    expect(sessionStorage.getItem(OLD_DRAFT_KEY)).toBeNull()
  })
})

describe('storage that cannot be used', () => {
  it('does not throw when storage refuses to keep the text', () => {
    const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })
    expect(() => saveDraft('local/S1', 'hi')).not.toThrow()
    setItem.mockRestore()
    expect(stored()).toBeNull()
  })

  it.each([
    ['not JSON', 'nope'],
    ['an array', '["hi"]'],
    ['a string', '"hi"'],
    ['null', 'null'],
  ])('reads drafts that are %s as none, and saving replaces them', (_, raw) => {
    localStorage.setItem(DRAFT_STORAGE_KEY, raw)
    expect(loadDraft('local/S1')).toBeNull()
    saveDraft('local/S1', 'hi')
    expect(drafts()).toEqual({ 'local/S1': 'hi' })
  })

  it('skips entries that are not text', () => {
    localStorage.setItem(DRAFT_STORAGE_KEY, '{"local/S1":3,"local/S2":"yo"}')
    expect(loadDraft('local/S1')).toBeNull()
    expect(loadDraft('local/S2')).toBe('yo')
  })
})
