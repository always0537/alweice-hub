// A text file decoded piece by piece (PRD-37 C6): lines across pieces, characters split between
// two pieces, the byte-order mark, the last bytes kept, and the first line two readings differ.
import { describe, expect, it } from 'vitest'
import {
  appendBytes,
  createDoc,
  firstDifference,
  lineAt,
  lineCount,
  sameBytes,
  TAIL_BYTES,
  type TextDoc,
} from '../src/files/textDoc'

const enc = (s: string) => new TextEncoder().encode(s)
const lines = (doc: TextDoc) => Array.from({ length: lineCount(doc) }, (_, i) => lineAt(doc, i))

function fed(encoding: string, pieces: (string | number[])[]): TextDoc {
  const doc = createDoc(encoding)
  const all = pieces.map((p) => (typeof p === 'string' ? enc(p) : new Uint8Array(p)))
  const size = all.reduce((n, p) => n + p.length, 0)
  for (const p of all) appendBytes(doc, p, size, 1)
  return doc
}

describe('TextDoc (V12)', () => {
  it('splits lines across pieces, without their \\r', () => {
    expect(lines(fed('utf-8', ['a\r', '\nb\n', 'c']))).toEqual(['a', 'b', 'c'])
  })

  it('decodes a character split between two pieces', () => {
    expect(lines(fed('big5', [[0xa4, 0xa4, 0xa4], [0xe5]]))).toEqual(['中文'])
    expect(lines(fed('utf-8', [[0xe4, 0xb8], [0xad]]))).toEqual(['中'])
  })

  it("leaves out UTF-16's byte-order mark", () => {
    const doc = fed('utf-16le', [[0xff, 0xfe, 0x61, 0x00, 0x0a, 0x00, 0x62, 0x00]])
    expect(lines(doc)).toEqual(['a', 'b'])
  })

  it('a last line without a new line counts; a new line at the end adds none', () => {
    expect(lineCount(fed('utf-8', ['a\nb']))).toBe(2)
    expect(lines(fed('utf-8', ['a\n']))).toEqual(['a'])
  })

  it('an encoding the browser does not know reads as UTF-8', () => {
    expect(createDoc('no-such-encoding').encoding).toBe('utf-8')
  })
})

describe('TextDoc tail (V13)', () => {
  it('keeps the last 64 KiB read and where they start', () => {
    const doc = createDoc('utf-8')
    const total = 100 * 1024
    const all = new Uint8Array(total).map((_, i) => 97 + (i % 26))
    appendBytes(doc, all.subarray(0, 30000), total, 1)
    appendBytes(doc, all.subarray(30000), total, 1)
    expect(doc.loaded).toBe(total)
    expect(doc.tail.length).toBe(TAIL_BYTES)
    expect(doc.tailStart).toBe(total - TAIL_BYTES)
    expect(sameBytes(doc.tail, all.subarray(total - TAIL_BYTES))).toBe(true)
  })

  it('the first line that differs', () => {
    expect(firstDifference(['a', 'b', 'c'], ['a', 'x', 'c'])).toBe(1)
    expect(firstDifference(['a', 'b'], ['a', 'b'])).toBe(2)
    expect(firstDifference(['a', 'b', 'c'], ['a', 'b'])).toBe(2)
  })

  it('compares bytes', () => {
    expect(sameBytes(enc('abc'), enc('abc'))).toBe(true)
    expect(sameBytes(enc('abc'), enc('abd'))).toBe(false)
    expect(sameBytes(enc('ab'), enc('abc'))).toBe(false)
  })
})
