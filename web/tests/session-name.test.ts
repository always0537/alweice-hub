import { describe, expect, it } from 'vitest'
import { cleanTyped, cutToLimit, NAME_LIMIT, normalizeName } from '../src/sessionName'

const FAMILY = '\u{1F468}\u200D\u{1F469}\u200D\u{1F467}'

describe('session name', () => {
  it('typed text turns line breaks and controls into spaces', () => {
    expect(cleanTyped('a\r\nb')).toBe('a b')
    for (const brk of ['\r', '\n', '\u000B', '\u000C', '\u0085', '\u2028', '\u2029']) {
      expect(cleanTyped(`a${brk}b`)).toBe('a b')
    }
    expect(cleanTyped('a\tb\u0007c\u0000d\u007Fe')).toBe('a b c d e')
    // The ends stay while typing.
    expect(cleanTyped(' a \n')).toBe(' a  ')
  })

  it('normalizes like the core', () => {
    expect(normalizeName('  x \u3000')).toBe('x')
    expect(normalizeName('\u00A0x')).toBe('x')
    expect(normalizeName('\uFEFFx')).toBe('\uFEFFx')
    expect(normalizeName(' a  b ')).toBe('a  b')
    expect(normalizeName('\na\r\nb\t')).toBe('a b')
    expect(normalizeName(' \n\t ')).toBe('')
  })

  it('cuts at 200 graphemes without splitting one', () => {
    expect(NAME_LIMIT).toBe(200)
    expect(cutToLimit('中'.repeat(201))).toBe('中'.repeat(200))
    expect(cutToLimit('中'.repeat(200))).toBe('中'.repeat(200))
    expect(cutToLimit('a'.repeat(199) + FAMILY + 'b')).toBe('a'.repeat(199) + FAMILY)
    expect(cutToLimit('e\u0301'.repeat(201))).toBe('e\u0301'.repeat(200))
    expect(cutToLimit('short')).toBe('short')
  })
})
