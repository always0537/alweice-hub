const MAX_BYTES = 128 * 1024
/** The second one starts with the one character that stands for `ESC[`. */
const PASTE_ENDS = ['\x1b[201~', '\x9b201~']
const LINE_END = /\r\n|\r|\n/

/** What a program asks to copy with OSC 52, or null: it may not read, nor copy too much. */
export function textToCopy(data: string): string | null {
  const encoded = data.slice(data.indexOf(';') + 1)
  let decoded: string
  try {
    decoded = atob(encoded)
  } catch {
    return null
  }
  if (decoded.length === 0 || decoded.length > MAX_BYTES) return null
  return new TextDecoder().decode(Uint8Array.from(decoded, (char) => char.charCodeAt(0)))
}

export function withoutPasteEnd(text: string): string {
  const kept: string[] = []
  for (const char of text) {
    kept.push(char)
    if (char !== '~') continue
    const end = PASTE_ENDS.find((end) => kept.slice(-end.length).join('') === end)
    if (end !== undefined) kept.length -= end.length
  }
  return kept.join('')
}

export const asTyped = (text: string): string => text.replaceAll('\r\n', '\r').replaceAll('\n', '\r')

export function linesRunAtOnce(text: string): number {
  const lines = text.split(LINE_END)
  if (lines.length === 1) return 0
  return lines.at(-1) === '' ? lines.length - 1 : lines.length
}
