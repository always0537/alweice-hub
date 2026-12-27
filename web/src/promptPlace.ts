// Where one is in a system prompt (PRD-65), the same for the text as it reads and as it is edited:
// a line of it, and how far into that. Read, a block (a paragraph, an item, a code block) can hold
// many lines, each then taking an equal share of its height.
import type { Place } from './files/edit/editor'
import { type BlockBox, topAnchor } from './files/markdownFile'

/** The place of one prompt, kept while something else is shown; `null`: its very top. */
export interface Spot {
  place: Place | null
}

/** What stays in sight of a line that is not as high here as it was scrolled past. */
const IN_SIGHT = 24

/** `offset` into something `height` px high, some of which is still seen then. */
export function offsetIn(offset: number, height: number): number {
  return offset > height - 1 ? Math.max(0, height - IN_SIGHT) : offset
}

function lastWhere(boxes: readonly BlockBox[], test: (box: BlockBox) => boolean): number {
  let at = boxes.length - 1
  while (at >= 0 && !test(boxes[at]!)) at--
  return at
}

/** The lines (from 0, `end` not included) the block at `i` holds itself, and their height. */
function linesOf(boxes: readonly BlockBox[], i: number, lines: readonly string[]) {
  const { line, top, bottom } = boxes[i]!
  // One inside it, such as a list in an item, has its own lines.
  const next = boxes.slice(i + 1).find((box) => box.line > line)
  const start = line - 1
  let end = next ? next.line - 1 : lines.length
  // Nothing is drawn of the empty ones after it: they must not get a share.
  while (end > start + 1 && lines[end - 1]!.trim() === '') end--
  const height = Math.max(0, Math.min(bottom, next?.top ?? bottom) - top)
  return { start, end, top, height, share: height / (end - start) }
}

/** The place at the top of a view scrolled to `scrollTop`, whose blocks are `boxes`. */
export function placeAt(
  boxes: readonly BlockBox[],
  scrollTop: number,
  lines: readonly string[],
): Place | null {
  const anchor = scrollTop <= 0 ? null : topAnchor(boxes, scrollTop)
  if (!anchor) return null
  const top = scrollTop - anchor.offset
  const at = lastWhere(boxes, (box) => box.line === anchor.line && Math.abs(box.top - top) < 0.1)
  const { start, end, share } = linesOf(boxes, at, lines)
  if (anchor.offset <= 0 || share === 0) return { line: start, offset: anchor.offset }
  const nth = Math.min(end - start - 1, Math.floor(anchor.offset / share))
  return { line: start + nth, offset: anchor.offset - nth * share }
}

/** The way back from `placeAt`, also in another layout or text. */
export function scrollTopOf(
  boxes: readonly BlockBox[],
  place: Place | null,
  lines: readonly string[],
): number | 'end' {
  if (!place) return 0
  if (place.line >= lines.length) return 'end'
  const at = lastWhere(boxes, (box) => box.line - 1 <= place.line)
  if (at < 0) return 0
  const { start, end, top, height, share } = linesOf(boxes, at, lines)
  if (place.line >= end) return top + offsetIn(height, height)
  return top + (place.line - start) * share + offsetIn(place.offset, share)
}
