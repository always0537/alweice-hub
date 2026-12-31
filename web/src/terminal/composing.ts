/** Android's keyboard composes every word, and it stays composed until the field loses the focus. */
export function finishComposition(field: HTMLTextAreaElement): void {
  field.blur()
  field.focus({ preventScroll: true })
}

export const isLatin = (text: string): boolean => /^[\x20-\x7e]+$/.test(text)
