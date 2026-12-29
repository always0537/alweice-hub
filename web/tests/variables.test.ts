// The variables of a machine's agents (PRD-68), without the page: pasted lines, reading, saving,
// deleting and the changes of others.
import { describe, expect, it } from 'vitest'
import { readLines } from '../src/variables'

describe('pasted lines', () => {
  it.each<[string, string, Record<string, string>]>([
    ['either line ending', 'A=1\r\nB=2\nC=3', { A: '1', B: '2', C: '3' }],
    ['nothing to read', '\n  \t\r\n# A=1\n  # B=2\n', {}],
    ['a second "="', 'A=b=c', { A: 'b=c' }],
    ['spaces', ' A = b ', { A: ' b ' }],
    ['quotes', 'A="x"', { A: '"x"' }],
    ['a "#" in the value', 'A=#x', { A: '#x' }],
    ['an empty value', 'A=', { A: '' }],
    ['the same name twice', 'A=1\nB=2\nA=3', { A: '3', B: '2' }],
    ['a lone return in the value', 'A=1\r2', { A: '1\r2' }],
  ])('%s (V1)', (_, text, expected) => {
    const { items, problems } = readLines(text)
    expect(Object.fromEntries(items.map(({ name, value }) => [name, value]))).toEqual(expected)
    expect(items).toHaveLength(Object.keys(expected).length)
    expect(problems).toEqual([])
  })

  it('that cannot be saved, by their number, beside those that can (V2)', () => {
    const text = [
      '# comment',
      'no equals sign',
      '',
      ' =x',
      'A\0B=1',
      'A\rB=1',
      'C=\0',
      `D=${'x'.repeat(32_000)}`,
      `E=${'x'.repeat(31_999)}`,
      `F=${'😀'.repeat(16_000)}`,
      'G=1',
    ].join('\n')
    const { items, problems } = readLines(text)
    expect(items.map(({ name }) => name)).toEqual(['E', 'G'])
    expect(problems).toEqual([
      { line: 2, reason: 'there is no "="' },
      { line: 4, reason: 'there is no name' },
      { line: 5, reason: "it has a character that can't be used" },
      { line: 6, reason: "it has a character that can't be used" },
      { line: 7, reason: "it has a character that can't be used" },
      { line: 8, reason: 'it is longer than 32,000 characters' },
      { line: 10, reason: 'it is longer than 32,000 characters' },
    ])
  })
})
