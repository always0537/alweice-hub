// A system prompt's file and what is shown of it (PRD-65), and what is typed and not saved yet.
import { Chunk } from '@codemirror/merge'
import { diffArrays } from 'diff'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  clearPromptDrafts,
  forgetPromptDraft,
  keepPromptDrafts,
  keepPromptMachines,
  PROMPT_DRAFTS_KEY,
  promptDraftsOf,
  savePromptDraft,
} from '../src/promptDrafts'
import { toFull, toShown } from '../src/promptText'

vi.mock('diff', { spy: true })

afterEach(() => void vi.restoreAllMocks())

const BOM = '\uFEFF'

describe('the line endings of a file', () => {
  it('are shown as one kind, without the BOM', () => {
    expect(toShown(`${BOM}a\r\nb\rc\nd`)).toBe('a\nb\nc\nd')
  })

  const MIXED = 'one\r\ntwo\nthree\r\nfour\nfive\r\n'
  it.each<[string, string | null, string, string]>([
    ['nothing changed', MIXED, 'one\ntwo\nthree\nfour\nfive\n', MIXED],
    ['the start changed', MIXED, 'ONE\ntwo\nthree\nfour\nfive\n', 'ONE\r\ntwo\nthree\r\nfour\nfive\r\n'],
    ['an LF line changed', MIXED, 'one\nTWO\nthree\nfour\nfive\n', 'one\r\nTWO\r\nthree\r\nfour\nfive\r\n'],
    ['the end changed', MIXED, 'one\ntwo\nthree\nfour\nFIVE\n', 'one\r\ntwo\nthree\r\nfour\nFIVE\r\n'],
    ['a line added', MIXED, 'one\ntwo\nnew\nthree\nfour\nfive\n', 'one\r\ntwo\nnew\r\nthree\r\nfour\nfive\r\n'],
    ['a line removed', MIXED, 'one\nthree\nfour\nfive\n', 'one\r\nthree\r\nfour\nfive\r\n'],
    ['the last line without an ending now', MIXED, 'one\ntwo\nthree\nfour\nfive', MIXED.slice(0, -2)],
    ['emptied', MIXED, '', ''],
    ['no ending at the end, another line after it', 'a\nb\r\nc\r\nd', 'a\nb\nc\nd\ne', 'a\nb\r\nc\r\nd\r\ne'],
    ['as many of each: the first', 'a\nb\r\nc', 'a\nb\nc\nd', 'a\nb\r\nc\nd'],
    ['no ending at all', 'a', 'a\nb', 'a\nb'],
    ['a BOM', `${BOM}a\r\nb`, 'a\nB\n', `${BOM}a\r\nB\r\n`],
    ['a BOM, emptied', `${BOM}a\r\nb`, '', BOM],
    ['old Mac endings', 'a\rb\rc', 'a\nx\nb\nc', 'a\rx\rb\rc'],
    ['an empty line after a lone CR', 'a\rb\nc\nd\n', 'a\n\nb\nc\nd\n', 'a\r\rb\nc\nd\n'],
    ['a new line before an empty one with LF', 'a\rb\rc\rd\n\ne', 'a\nb\nc\nd\nx\n\ne', 'a\rb\rc\rd\nx\r\n\ne'],
    ['only the line between a lone CR and an empty one removed', 'a\rb\n\nc', 'a\n\nc', 'a\r\rc'],
    ['a new file', null, 'a\nb\n', 'a\nb\n'],
    ['an empty file', '', 'a\nb', 'a\nb'],
  ])('%s (V6)', (_, full, shown, written) => {
    expect(toFull(full, shown)).toBe(written)
  })

  it('stay with every line nobody touched, whatever is edited (V6)', () => {
    let seed = 7
    const random = (n: number) => (seed = (seed * 48271) % 2147483647) % n
    for (let round = 0; round < 300; round++) {
      // Lines much like one another, as those of a list are, but never the same twice.
      const before = Array.from({ length: 1 + random(40) }, (_, i) => ({
        text: `- line ${i} of ${random(3)}`,
        end: random(2) === 0 ? '\r\n' : '\n',
      }))
      const full = before.map((line) => line.text + line.end).join('')
      const after: { text: string; end?: string }[] = [...before]
      for (let edit = 0; edit <= random(4); edit++) {
        const made = { text: `- new ${round}.${edit} of ${random(3)}` }
        after.splice(random(after.length + 1), random(3), ...(random(4) === 0 ? [] : [made]))
      }
      const shown = after.map((line) => `${line.text}\n`).join('')
      const written = toFull(full, shown)
      expect(toShown(written)).toBe(shown)
      const lines = written.match(/[^\r\n]*(?:\r\n|\n)/g) ?? []
      for (const [i, { text, end }] of after.entries()) {
        if (end !== undefined) expect(lines[i]).toBe(text + end)
      }
    }
  })

  it('never make one line of two, whatever mix the file has', () => {
    let seed = 11
    const random = (n: number) => (seed = (seed * 48271) % 2147483647) % n
    const line = () => ['', '', 'a', 'b', 'c'][random(5)]!
    for (let round = 0; round < 3000; round++) {
      const before = Array.from({ length: 1 + random(8) }, line)
      const full = before.map((text) => text + ['\r', '\n', '\r\n'][random(3)]!).join('')
      const after = toShown(full).split('\n')
      after.splice(random(after.length), random(3), ...Array.from({ length: random(3) }, line))
      expect(toShown(toFull(full, after.join('\n')))).toBe(after.join('\n'))
    }
  })

  it('ten thousand lines, all replaced: right, and never looked at without a limit (V7)', () => {
    const build = vi.spyOn(Chunk, 'build')
    const lines = (word: string) => Array.from({ length: 10_000 }, (_, i) => `${word} ${i * 7}`)
    const full = lines('before').join('\r\n')
    const after = lines('something else')
    expect(toFull(full, after.join('\n'))).toBe(after.join('\r\n'))
    expect(build).toHaveBeenCalledOnce()
    expect(build.mock.calls[0]![2]).toEqual({ scanLimit: 500, timeout: 200 })
    expect(diffArrays).toHaveBeenCalled()
    for (const call of vi.mocked(diffArrays).mock.calls) {
      expect(call[2]).toEqual({ maxEditLength: 1000 })
    }
  })
})

describe('what is typed and not saved', () => {
  beforeEach(() => {
    localStorage.clear()
    clearPromptDrafts()
  })
  const stored = () => JSON.parse(localStorage.getItem(PROMPT_DRAFTS_KEY) ?? 'null') as unknown
  const of = (m: string) => Object.fromEntries(promptDraftsOf(m))
  const refuse = () =>
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })

  it('is kept for each agent of each machine, and only that one is changed (V8)', () => {
    savePromptDraft('local', 'A1', { text: 'one', base: 'h1' })
    savePromptDraft('m1', 'A1', { text: 'two', base: null })
    // As another window writes it.
    const other = { ...(stored() as object), 'local/A2': { text: 'other', base: 'h2' } }
    localStorage.setItem(PROMPT_DRAFTS_KEY, JSON.stringify(other))
    savePromptDraft('local', 'A1', { text: 'one!', base: 'h1' })
    expect(stored()).toEqual({
      'local/A1': { text: 'one!', base: 'h1' },
      'm1/A1': { text: 'two', base: null },
      'local/A2': { text: 'other', base: 'h2' },
    })
    expect(of('m1')).toEqual({ A1: { text: 'two', base: null } })

    forgetPromptDraft('local', 'A1')
    expect(of('local')).toEqual({ A2: { text: 'other', base: 'h2' } })
    forgetPromptDraft('local', 'A2')
    forgetPromptDraft('m1', 'A1')
    expect(localStorage.getItem(PROMPT_DRAFTS_KEY)).toBeNull()
  })

  it.each(['nope', '[1]', '"x"', 'null', '{"local/A1":3,"local/A2":{"text":"x"}}'])(
    'broken storage (%s) holds none, and is replaced (V8)',
    (raw) => {
      localStorage.setItem(PROMPT_DRAFTS_KEY, raw)
      expect(of('local')).toEqual({})
      savePromptDraft('local', 'A3', { text: 'x', base: null })
      expect(stored()).toEqual({ 'local/A3': { text: 'x', base: null } })
    },
  )

  it('stays in the page when storage refuses it (V8)', () => {
    savePromptDraft('local', 'A1', { text: 'old', base: 'h' })
    savePromptDraft('local', 'A2', { text: 'gone', base: 'h' })
    const refused = refuse()
    savePromptDraft('local', 'A1', { text: 'new', base: 'h' })
    forgetPromptDraft('local', 'A2')
    expect(of('local')).toEqual({ A1: { text: 'new', base: 'h' } })
    refused.mockRestore()
    savePromptDraft('local', 'A1', { text: 'newer', base: 'h' })
    expect(stored()).toMatchObject({ 'local/A1': { text: 'newer', base: 'h' } })
    expect(of('local')).toEqual({ A1: { text: 'newer', base: 'h' } })
  })

  it('is forgotten all together, also what storage refused (V8)', () => {
    savePromptDraft('local', 'A1', { text: 'x', base: null })
    refuse()
    savePromptDraft('m1', 'A2', { text: 'y', base: null })
    clearPromptDrafts()
    expect([of('local'), of('m1')]).toEqual([{}, {}])
    expect(localStorage.getItem(PROMPT_DRAFTS_KEY)).toBeNull()
  })

  it('goes with its agent, and with its machine', () => {
    for (const [m, id] of [['local', 'A1'], ['local', 'A2'], ['m1', 'A1'], ['m2', 'A1']] as const) {
      savePromptDraft(m, id, { text: 'x', base: null })
    }
    keepPromptDrafts('local', ['A2'])
    keepPromptMachines(['m2'])
    expect(Object.keys(stored() as object)).toEqual(['local/A2', 'm2/A1'])
  })
})
