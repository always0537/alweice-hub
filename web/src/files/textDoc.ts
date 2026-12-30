// The decoder is never flushed: it holds a character cut between two pieces until the rest comes.
import { texts } from '../texts'

export const TAIL_BYTES = 65536

export const ENCODINGS: readonly string[] = [
  'utf-8',
  'utf-16le',
  'utf-16be',
  'big5',
  'gbk',
  'gb18030',
  'shift_jis',
  'euc-jp',
  'euc-kr',
  'windows-1252',
]

export interface TextDoc {
  encoding: string
  decoder: TextDecoder
  lines: string[]
  pending: string
  loaded: number
  size: number
  mtime: number
  tail: Uint8Array
  tailStart: number
  maxCols: number
}

export function encodingLabel(name: string): string {
  return texts.encodingName[name] ?? name.toUpperCase()
}

export function createDoc(encoding: string): TextDoc {
  let decoder: TextDecoder
  let name = encoding
  try {
    decoder = new TextDecoder(encoding)
  } catch {
    decoder = new TextDecoder('utf-8')
    name = 'utf-8'
  }
  return {
    encoding: name,
    decoder,
    lines: [],
    pending: '',
    loaded: 0,
    size: 0,
    mtime: 0,
    tail: new Uint8Array(0),
    tailStart: 0,
    maxCols: 0,
  }
}

const TAB_EXTRA = 3

function widthOf(line: string): number {
  let tabs = 0
  for (let i = line.indexOf('\t'); i >= 0; i = line.indexOf('\t', i + 1)) tabs++
  return line.length + tabs * TAB_EXTRA
}

const withoutCr = (line: string) => (line.endsWith('\r') ? line.slice(0, -1) : line)

export function appendBytes(doc: TextDoc, bytes: Uint8Array, size: number, mtime: number): void {
  const parts = (doc.pending + doc.decoder.decode(bytes, { stream: true })).split('\n')
  doc.pending = parts.pop()!
  for (const part of parts) {
    const line = withoutCr(part)
    doc.lines.push(line)
    const w = widthOf(line)
    if (w > doc.maxCols) doc.maxCols = w
  }
  const w = widthOf(withoutCr(doc.pending))
  if (w > doc.maxCols) doc.maxCols = w
  doc.loaded += bytes.length
  doc.size = size
  doc.mtime = mtime
  if (bytes.length >= TAIL_BYTES) {
    doc.tail = bytes.slice(bytes.length - TAIL_BYTES)
  } else if (bytes.length > 0) {
    const keep = Math.min(doc.tail.length, TAIL_BYTES - bytes.length)
    const tail = new Uint8Array(keep + bytes.length)
    tail.set(doc.tail.subarray(doc.tail.length - keep), 0)
    tail.set(bytes, keep)
    doc.tail = tail
  }
  doc.tailStart = doc.loaded - doc.tail.length
}

export function lineCount(doc: TextDoc): number {
  return doc.lines.length + (doc.pending !== '' ? 1 : 0)
}

export function lineAt(doc: TextDoc, i: number): string {
  return i < doc.lines.length ? doc.lines[i]! : withoutCr(doc.pending)
}

export function linesOf(doc: TextDoc): readonly string[] {
  return doc.pending === '' ? doc.lines : [...doc.lines, withoutCr(doc.pending)]
}

export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
  return true
}

export function firstDifference(a: readonly string[], b: readonly string[]): number {
  const n = Math.min(a.length, b.length)
  for (let i = 0; i < n; i++) if (a[i] !== b[i]) return i
  return n
}
