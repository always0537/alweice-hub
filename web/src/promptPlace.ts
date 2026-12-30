import type { Place } from './files/edit/editor'
import { type BlockBox, topAnchor } from './files/markdownFile'

export interface Spot {
  place: Place | null
}

const IN_SIGHT = 24

export function offsetIn(offset: number, height: number): number {
  return offset > height - 1 ? Math.max(0, height - IN_SIGHT) : offset
}

function lastWhere(boxes: readonly BlockBox[], test: (box: BlockBox) => boolean): number {
  let at = boxes.length - 1
  while (at >= 0 && !test(boxes[at]!)) at--
  return at
}

function linesOf(boxes: readonly BlockBox[], i: number, lines: readonly string[]) {
  const { line, top, bottom } = boxes[i]!
  const next = boxes.slice(i + 1).find((box) => box.line > line)
  const start = line - 1
  let end = next ? next.line - 1 : lines.length
  while (end > start + 1 && lines[end - 1]!.trim() === '') end--
  const height = Math.max(0, Math.min(bottom, next?.top ?? bottom) - top)
  return { start, end, top, height, share: height / (end - start) }
}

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
