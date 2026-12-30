// Not all browsers have scroll anchoring, which would keep the place as the width changes.

const BLOCKS = 'li, p, pre, h1, h2, h3, h4, h5, h6, blockquote, tr, hr, button, iframe'
const LINE = 24

interface TopLine {
  at: number
  offset: number
}

export interface TopBlock {
  el: Element
  offset: number
  height: number
  line: TopLine | null
}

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

function boxOf(el: Element): { top: number; height: number } {
  const { top, bottom } = el.getBoundingClientRect()
  const inner = el.querySelector(BLOCKS)
  const end = inner ? inner.getBoundingClientRect().top : bottom
  return { top, height: end - top }
}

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
