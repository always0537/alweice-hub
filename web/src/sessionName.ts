// The rules the core applies to a conversation's name, so the field shows what will be saved.
// The core is the authority and checks again.

/** The most graphemes a name may have. */
export const NAME_LIMIT = 200

// `\r\n` first so it becomes one space; then the other line breaks and the control characters
// (Unicode category Cc, which covers `\r`, `\n`, U+000B, U+000C and U+0085; Zl is U+2028 and Zp
// is U+2029).
const BREAKS = /\r\n|[\p{Cc}\p{Zl}\p{Zp}]/gu

/** Turns each line break and control character into a space; keeps the spaces at the ends. */
export function cleanTyped(text: string): string {
  return text.replace(BREAKS, ' ')
}

/** The name as the core saves it, before the length check. Not `.trim()`: it also drops U+FEFF,
 *  which the core keeps. */
export function normalizeName(text: string): string {
  return cleanTyped(text).replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '')
}

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

/** Keeps the first `NAME_LIMIT` graphemes. */
export function cutToLimit(text: string): string {
  // A grapheme is at least one UTF-16 unit.
  if (text.length <= NAME_LIMIT) return text
  let kept = ''
  let count = 0
  for (const { segment } of graphemes.segment(text)) {
    if (count === NAME_LIMIT) return kept
    kept += segment
    count++
  }
  return text
}
