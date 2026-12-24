/** Measuring text, which jsdom cannot: a test replaces it. */
export const textLines = {
  /** Whether the text of `el` is longer than `lines` lines, also when it is cut to fewer. */
  isOver(el: HTMLElement, lines: number): boolean {
    // Half a line more: a character from another font can make a line a little higher.
    return el.scrollHeight > (lines + 0.5) * parseFloat(getComputedStyle(el).lineHeight)
  },
}
