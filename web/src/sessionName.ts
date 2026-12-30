export const NAME_LIMIT = 200

// Cc covers `\r`, `\n`, U+000B, U+000C and U+0085; Zl is U+2028 and Zp is U+2029.
const BREAKS = /\r\n|[\p{Cc}\p{Zl}\p{Zp}]/gu

export function cleanTyped(text: string): string {
  return text.replace(BREAKS, ' ')
}

/** Not `.trim()`: it also drops U+FEFF, which the core keeps. */
export function normalizeName(text: string): string {
  return cleanTyped(text).replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '')
}

const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

export function cutToLimit(text: string): string {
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
