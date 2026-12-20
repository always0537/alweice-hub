// A text file as read so far, piece by piece (PRD-37 C6): its bytes decoded into lines as they
// come, a multi-byte character split between two pieces included. The decoder is never flushed,
// so a file that grows goes on with the same one; a character cut at the end of what was read
// stays inside it until the rest comes. The last bytes read are kept to tell, once the file
// changed, whether it only grew at its end.
import { texts } from '../texts'

/** How many of the last bytes read are kept to compare. */
export const TAIL_BYTES = 65536

/** The encodings the text viewer offers, in this order. */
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
  /** Every line that ended (with `\n`), without its `\r`. */
  lines: string[]
  /** What was decoded after the last `\n`. */
  pending: string
  /** The bytes read so far: where the next piece starts. */
  loaded: number
  size: number
  mtime: number
  tail: Uint8Array
  /** Where `tail` starts in the file. */
  tailStart: number
  /** The longest line's width in characters, a tab counted as 4. */
  maxCols: number
}

/** What encoding `name` is called. */
export function encodingLabel(name: string): string {
  return texts.encodingName[name] ?? name.toUpperCase()
}

/** A document read in `encoding`, or in UTF-8 when the browser does not know that one. */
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

/** Adds the next `bytes` of the file, whose size and time the answer gave. */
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

/** The lines shown: those that ended, and what came after the last one. */
export function lineCount(doc: TextDoc): number {
  return doc.lines.length + (doc.pending !== '' ? 1 : 0)
}

export function lineAt(doc: TextDoc, i: number): string {
  return i < doc.lines.length ? doc.lines[i]! : withoutCr(doc.pending)
}

/** Every line shown, as an array (a copy only when there is a last line without its `\n`). */
export function linesOf(doc: TextDoc): readonly string[] {
  return doc.pending === '' ? doc.lines : [...doc.lines, withoutCr(doc.pending)]
}

export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
  return true
}

/** The first line that differs; the shorter length when one starts the other. */
export function firstDifference(a: readonly string[], b: readonly string[]): number {
  const n = Math.min(a.length, b.length)
  for (let i = 0; i < n; i++) if (a[i] !== b[i]) return i
  return n
}
