const MAX_BYTES = 16 * 1024
/** The Hub closes a connection with a message over 64 KiB, and a control character takes 6 there. */
const MAX_JSON_BYTES = 60 * 1024

const REPORT = /^\x1b\[(?:[IO]|<\d+;\d+;\d+[Mm]|M[^]{3})$/

/** What xterm.js sends by itself: that it has the focus or not, and what the mouse does. */
export const isReport = (data: string): boolean => REPORT.test(data)

const isLoneSurrogate = (code: number) => code >= 0xd800 && code <= 0xdfff

function bytesOf(code: number): number {
  if (code < 0x80) return 1
  if (code < 0x800) return 2
  return code < 0x10000 ? 3 : 4
}

function jsonBytesOf(char: string, code: number): number {
  if (code < 0x20) return 6
  return char === '"' || char === '\\' ? 2 : bytesOf(code)
}

export function piecesOf(data: string): string[] {
  const pieces: string[] = []
  let piece = ''
  let bytes = 0
  let jsonBytes = 0
  for (const found of data) {
    const char = isLoneSurrogate(found.codePointAt(0)!) ? '\ufffd' : found
    const code = char.codePointAt(0)!
    const more = bytesOf(code)
    const moreJson = jsonBytesOf(char, code)
    if (bytes + more > MAX_BYTES || jsonBytes + moreJson > MAX_JSON_BYTES) {
      pieces.push(piece)
      piece = ''
      bytes = 0
      jsonBytes = 0
    }
    piece += char
    bytes += more
    jsonBytes += moreJson
  }
  if (piece !== '') pieces.push(piece)
  return pieces
}
