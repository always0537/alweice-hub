// What the reader of a conversation has at the top, down to the paragraph (PRD-42): when the width
// changes the lines wrap anew, and the same distance from the top of a long answer is then another
// paragraph's. Browsers with scroll anchoring would keep it by themselves, but not all have that.

/** The blocks a conversation is made of; what is in none of them is no taller than a line. */
const BLOCKS = 'li, p, pre, h1, h2, h3, h4, h5, h6, blockquote, tr, hr, button, iframe'
/** An offset leaving less than about a line of the block in view is not kept in px. */
const LINE = 24

/** A character of a block, by how many are before it, and how far its line is above the top. */
interface TopLine {
  at: number
  offset: number
}

export interface TopBlock {
  el: Element
  /** How far its top is above the top of the scrolled area, in px; negative when it is below. */
  offset: number
  height: number
  /** The line at the top; `null` when the block starts below the top or has no text. */
  line: TopLine | null
}

/** Where the characters of `el` are; `null` for one that is not drawn (collapsed white space). */
function charsOf(el: Element) {
  const nodes: { node: Text; start: number }[] = []
  let length = 0
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
  while (walker.nextNode()) {
    const node = walker.currentNode as Text
    nodes.push({ node, start: length })
    length += node.length
  }
  const range = document.createRange()
  const rectOf = (at: number): DOMRect | null => {
    const found = nodes.find((n) => at < n.start + n.node.length)
    if (!found) return null
    range.setStart(found.node, at - found.start)
    range.setEnd(found.node, at - found.start + 1)
    const rect = range.getBoundingClientRect()
    return rect.height > 0 ? rect : null
  }
  return { length, rectOf }
}

/**
 * The first line of `el` that is not above `top`. The lines follow each other, so half of them are
 * left out at a time.
 */
function lineAt(el: Element, top: number): TopLine | null {
  const { length, rectOf } = charsOf(el)
  let from = 0
  let to = length
  let line: TopLine | null = null
  while (from < to) {
    const middle = (from + to) >> 1
    let at = middle
    let rect = rectOf(at)
    while (!rect && ++at < to) rect = rectOf(at)
    if (rect && rect.bottom <= top) from = at + 1
    else {
      if (rect) line = { at, offset: top - rect.top }
      to = middle
    }
  }
  return line
}

/** Where `el` is, without the blocks in it: a list item's own text, not the list under it. */
function boxOf(el: Element): { top: number; height: number } {
  const { top, bottom } = el.getBoundingClientRect()
  const inner = el.querySelector(BLOCKS)
  const end = inner ? inner.getBoundingClientRect().top : bottom
  return { top, height: end - top }
}

/** The innermost block of `turn` at the top of `scroller`, or the next one when that is a gap. */
export function topBlock(scroller: Element, turn: Element): TopBlock | null {
  const top = scroller.getBoundingClientRect().top
  for (const el of turn.querySelectorAll(BLOCKS)) {
    const box = boxOf(el)
    if (box.height > 0 && box.top + box.height > top) {
      const offset = top - box.top
      return { el, offset, height: box.height, line: offset > 0 ? lineAt(el, top) : null }
    }
  }
  return null
}

/**
 * How far to scroll for `block` to be at the top as it was; `null` when it is not there any more.
 * One taller than the screen goes by how much of it was read, not by px: by the characters, as the
 * height counts lines that are not full too, or by the height when it has no text.
 */
export function backToBlock(scroller: Element, { el, offset, height, line }: TopBlock): number | null {
  if (!scroller.contains(el)) return null
  const now = boxOf(el)
  if (now.height <= 0) return null
  const screen = scroller.clientHeight
  const byShare =
    offset > 0 && (height > screen || now.height > screen || offset > now.height - LINE)
  const top = scroller.getBoundingClientRect().top
  if (!byShare) return now.top - top + offset
  const rect = line && charsOf(el).rectOf(line.at)
  if (line && rect) return rect.top - top + line.offset
  return now.top - top + (offset / height) * now.height
}
