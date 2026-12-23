// How the main area is split (PRD-42): a tree whose leaves are the parts, each with its own tabs,
// and where each part is, worked out from the tree and the size of the main area. Nothing here
// keeps a state or touches the page: what changes a layout takes the old one and gives a new one,
// in which everything that did not change is the same object, or the very same layout when nothing
// did.
//
// A split never holds one item only, nor a split of its own direction, so the tree has one shape
// for one picture. Only types come from tabs.ts, which imports this file.
import type { Tab } from './tabs'

/** `a1`, `a2`…: never used twice in a window. */
export type PartId = string
export type Side = 'left' | 'right' | 'top' | 'bottom'
/** In px, from the main area's top left corner. */
export type Size = { width: number; height: number }
export type Rect = { x: number; y: number; width: number; height: number }

export type PartBox = { kind: 'part'; id: PartId; tabs: Tab[]; active: string | null }
export type SplitBox = {
  kind: 'split'
  dir: 'row' | 'column'
  items: Box[]
  /** Each item's share; together 1. */
  sizes: number[]
}
export type Box = PartBox | SplitBox
export interface Layout {
  root: Box
  current: PartId
}
export interface Divider {
  /** The place in `items` at each level, from the root to the split. */
  path: number[]
  /** The item on its left, or above it. */
  index: number
  dir: 'row' | 'column'
  rect: Rect
}

/** The smallest a part is made, as long as the main area has room for it. */
export const PART_MIN = { width: 320, height: 200 }
const DIVIDER = 8

/** What tells a tab from every other one. */
export function tabKey(tab: Tab): string {
  return tab.kind === 'session'
    ? `session\u0000${tab.machine}\u0000${tab.id}`
    : `file\u0000${tab.machine}\u0000${tab.path}`
}

/** The parts in `box`, from left to right and from top to bottom. */
export function partsIn(box: Box): PartBox[] {
  return box.kind === 'part' ? [box] : box.items.flatMap(partsIn)
}

/** The part a tab is in; `null` when it is in none. */
export function partWith(box: Box, key: string): PartBox | null {
  return partsIn(box).find((p) => p.tabs.some((t) => tabKey(t) === key)) ?? null
}

const sum = (numbers: number[]) => numbers.reduce((a, b) => a + b, 0)
const along = (dir: SplitBox['dir'], size: Size) => (dir === 'row' ? size.width : size.height)

export function minSize(box: Box): Size {
  if (box.kind === 'part') return PART_MIN
  const mins = box.items.map(minSize)
  const widths = mins.map((m) => m.width)
  const heights = mins.map((m) => m.height)
  return box.dir === 'row'
    ? { width: sum(widths), height: Math.max(...heights) }
    : { width: Math.max(...widths), height: sum(heights) }
}

/** How long each item of `split` is along its direction, in a split `total` long. */
function lengths(split: SplitBox, total: number): number[] {
  const mins = split.items.map((item) => along(split.dir, minSize(item)))
  const least = sum(mins)
  if (least >= total) return mins.map((min) => (min / least) * total)
  // Raising one to its smallest takes from the others, which may bring one of them below its own.
  const raised = new Set<number>()
  for (;;) {
    const free = total - sum(mins.filter((_, i) => raised.has(i)))
    const shares = sum(split.sizes.filter((_, i) => !raised.has(i)))
    const out = mins.map((min, i) => (raised.has(i) ? min : (split.sizes[i]! / shares) * free))
    const low = out.flatMap((length, i) => (!raised.has(i) && length < mins[i]! ? [i] : []))
    if (low.length === 0) return out
    for (const i of low) raised.add(i)
  }
}

/** Where each item of `split` is when the split itself is at `rect`. */
function itemRects(split: SplitBox, rect: Rect): Rect[] {
  let at = 0
  return lengths(split, along(split.dir, rect)).map((length) => {
    const start = at
    at += length
    return split.dir === 'row'
      ? { ...rect, x: rect.x + start, width: length }
      : { ...rect, y: rect.y + start, height: length }
  })
}

/** Where every part is, and the dividers: these lie over the parts, centered on their border. */
export function rectsOf(box: Box, size: Size): { parts: Map<PartId, Rect>; dividers: Divider[] } {
  const parts = new Map<PartId, Rect>()
  const dividers: Divider[] = []
  const walk = (b: Box, rect: Rect, path: number[]) => {
    if (b.kind === 'part') {
      parts.set(b.id, rect)
      return
    }
    itemRects(b, rect).forEach((r, i) => {
      if (i > 0) {
        const line =
          b.dir === 'row'
            ? { ...rect, x: r.x - DIVIDER / 2, width: DIVIDER }
            : { ...rect, y: r.y - DIVIDER / 2, height: DIVIDER }
        dividers.push({ path, index: i - 1, dir: b.dir, rect: line })
      }
      walk(b.items[i]!, r, [...path, i])
    })
  }
  walk(box, { x: 0, y: 0, ...size }, [])
  return { parts, dividers }
}

/** Whether a part at `rect` has room for a second one on that side. */
export function canSplit(rect: Rect, side: Side): boolean {
  return side === 'left' || side === 'right'
    ? rect.width >= 2 * PART_MIN.width
    : rect.height >= 2 * PART_MIN.height
}

/** How near an edge is, as a share of the width or height, to mean that side and not the middle. */
const EDGE = 0.25

/** The side of `rect` the point is at, in a corner the nearer one; `null` in the middle. */
export function sideAt(rect: Rect, x: number, y: number): Side | null {
  const { width, height } = rect
  const left = x - rect.x
  const top = y - rect.y
  const near = (
    [
      ['left', left, width],
      ['right', width - left, width],
      ['top', top, height],
      ['bottom', height - top, height],
    ] as const
  ).filter(([, away, length]) => away < length * EDGE)
  return near.length === 0 ? null : near.reduce((a, b) => (b[1] < a[1] ? b : a))[0]
}

/** The split of these items: one item is itself, and a split of the same direction is merged. */
function joined(dir: SplitBox['dir'], items: Box[], sizes: number[]): Box {
  if (items.length === 1) return items[0]!
  const flat: { item: Box; size: number }[] = items.flatMap((item, i) =>
    item.kind === 'split' && item.dir === dir
      ? item.items.map((inner, j) => ({ item: inner, size: sizes[i]! * item.sizes[j]! }))
      : [{ item, size: sizes[i]! }],
  )
  return { kind: 'split', dir, items: flat.map((f) => f.item), sizes: flat.map((f) => f.size) }
}

/** `box` with `change` made to its parts: a part it gives `null` for goes. */
function replaced(box: Box, change: (part: PartBox) => Box | null): Box | null {
  if (box.kind === 'part') return change(box)
  const items = box.items.map((item) => replaced(item, change))
  if (items.every((item, i) => item === box.items[i])) return box
  const left = items.flatMap((item, i) => (item === null ? [] : [{ item, size: box.sizes[i]! }]))
  if (left.length === 0) return null
  const whole = left.length === items.length ? 1 : sum(left.map((l) => l.size))
  return joined(
    box.dir,
    left.map((l) => l.item),
    left.map((l) => l.size / whole),
  )
}

/** `layout` with `change` made to its parts; none of them goes. */
export function changeParts(layout: Layout, change: (part: PartBox) => PartBox): Layout {
  const root = replaced(layout.root, change)!
  return root === layout.root ? layout : { ...layout, root }
}

export function oneEmptyPart(id: PartId): Layout {
  return { root: { kind: 'part', id, tabs: [], active: null }, current: id }
}

/** Puts `tab` in part `id` as its `index`th; it is the current tab there, and the part current. */
export function withTab(layout: Layout, tab: Tab, id: PartId, index: number): Layout {
  const next = changeParts(layout, (p) => {
    if (p.id !== id) return p
    const at = Math.max(0, Math.min(index, p.tabs.length))
    return { ...p, tabs: [...p.tabs.slice(0, at), tab, ...p.tabs.slice(at)], active: tabKey(tab) }
  })
  return { ...next, current: id }
}

/** Puts `tab` in a new part `made` on that side of part `id`, half of its size, now current. */
export function withPart(
  layout: Layout,
  tab: Tab,
  id: PartId,
  side: Side,
  made: PartId,
): Layout {
  const part: PartBox = { kind: 'part', id: made, tabs: [tab], active: tabKey(tab) }
  const root = replaced(layout.root, (p) => {
    if (p.id !== id) return p
    const items = side === 'left' || side === 'top' ? [part, p] : [p, part]
    return {
      kind: 'split',
      dir: side === 'left' || side === 'right' ? 'row' : 'column',
      items,
      sizes: [0.5, 0.5],
    }
  })!
  return { root, current: made }
}

/**
 * Takes the tab out. The one on its right, else on its left, takes its place as the current one
 * of its part; a part left empty goes, unless it is the only one. `latest` picks the part used
 * last among those left, when it was the current one that went.
 */
export function withoutTab(
  layout: Layout,
  key: string,
  latest: (left: PartId[]) => PartId,
): Layout {
  const only = layout.root.kind === 'part'
  const root = replaced(layout.root, (p) => {
    const at = p.tabs.findIndex((t) => tabKey(t) === key)
    if (at < 0) return p
    if (p.tabs.length === 1 && !only) return null
    const tabs = p.tabs.filter((_, i) => i !== at)
    if (p.active !== key) return { ...p, tabs }
    const next = tabs[at] ?? tabs[at - 1]
    return { ...p, tabs, active: next ? tabKey(next) : null }
  })!
  if (root === layout.root) return layout
  const left = partsIn(root).map((p) => p.id)
  return { root, current: left.includes(layout.current) ? layout.current : latest(left) }
}

/** Makes the tab the current one of its part, and that part current. */
export function withCurrent(layout: Layout, key: string): Layout {
  const part = partWith(layout.root, key)
  if (part === null) return layout
  const next = changeParts(layout, (p) => (p === part && p.active !== key ? { ...p, active: key } : p))
  return next.current === part.id ? next : { ...next, current: part.id }
}

/**
 * Moves the divider after item `index` of the split at `path` by `delta` px, in a main area of
 * `size`. Only the two items beside it change, each down to its smallest at most.
 */
export function withDividerMoved(
  layout: Layout,
  path: number[],
  index: number,
  delta: number,
  size: Size,
): Layout {
  const moved = (box: Box, rect: Rect, rest: number[]): Box => {
    if (box.kind === 'part') return box
    const rects = itemRects(box, rect)
    const [step, ...below] = rest
    if (step !== undefined) {
      const inner = box.items[step]
      if (inner === undefined) return box
      const next = moved(inner, rects[step]!, below)
      return next === inner ? box : { ...box, items: box.items.map((item, i) => (i === step ? next : item)) }
    }
    const before = box.items[index]
    const after = box.items[index + 1]
    if (before === undefined || after === undefined) return box
    const now = rects.map((r) => along(box.dir, r))
    const both = now[index]! + now[index + 1]!
    const least = along(box.dir, minSize(before))
    const most = both - along(box.dir, minSize(after))
    const to = Math.max(least, Math.min(most, now[index]! + delta))
    // `most` below `least`: the main area is too small for both, and neither can give way.
    if (most < least || to === now[index]) return box
    // From what shows, not from the shares kept: an item raised to its smallest has less of one,
    // and the others would move.
    const total = along(box.dir, rect)
    now[index] = to
    now[index + 1] = both - to
    return { ...box, sizes: now.map((length) => length / total) }
  }
  const root = moved(layout.root, { x: 0, y: 0, ...size }, path)
  return root === layout.root ? layout : { ...layout, root }
}

/**
 * How long, in px, the item before a divider is, and how short and long dragging the divider can
 * make it; all the same when there is no room for either to give way.
 */
export function dividerRange(
  box: Box,
  size: Size,
  { path, index }: Pick<Divider, 'path' | 'index'>,
): { now: number; min: number; max: number } | null {
  let at = box
  let rect: Rect = { x: 0, y: 0, ...size }
  for (const step of path) {
    if (at.kind === 'part' || !at.items[step]) return null
    rect = itemRects(at, rect)[step]!
    at = at.items[step]
  }
  if (at.kind === 'part') return null
  const before = at.items[index]
  const after = at.items[index + 1]
  if (!before || !after) return null
  const all = lengths(at, along(at.dir, rect))
  const now = all[index]!
  const min = along(at.dir, minSize(before))
  const max = now + all[index + 1]! - along(at.dir, minSize(after))
  return max < min ? { now, min: now, max: now } : { now, min, max }
}

const isText = (x: unknown): x is string => typeof x === 'string'
export const fieldsOf = (x: unknown) =>
  typeof x === 'object' && x !== null ? (x as Record<string, unknown>) : null

/** `x` as a tab; `null` when it is not one. */
export function asTab(x: unknown): Tab | null {
  const t = fieldsOf(x)
  if (t === null || !isText(t.machine)) return null
  if (t.kind === 'session' && isText(t.id)) return { kind: 'session', machine: t.machine, id: t.id }
  if (t.kind !== 'file' || !isText(t.path)) return null
  const tab: Tab = { kind: 'file', machine: t.machine, path: t.path }
  if (t.mode === 'edit') tab.mode = 'edit'
  if (t.line === undefined) return tab
  if (!Number.isInteger(t.line) || (t.line as number) < 1) return null
  return { ...tab, line: t.line as number }
}

function asPart(b: Record<string, unknown>): PartBox | null {
  if (!isText(b.id) || !/^a[1-9]\d{0,14}$/.test(b.id) || !Array.isArray(b.tabs)) return null
  const tabs = b.tabs.map(asTab)
  if (!tabs.every((t) => t !== null)) return null
  if (b.active !== null && !tabs.some((t) => tabKey(t) === b.active)) return null
  return { kind: 'part', id: b.id, tabs, active: b.active as string | null }
}

function asBox(x: unknown): Box | null {
  const b = fieldsOf(x)
  if (b?.kind === 'part') return asPart(b)
  if (b?.kind !== 'split' || (b.dir !== 'row' && b.dir !== 'column')) return null
  if (!Array.isArray(b.items) || !Array.isArray(b.sizes)) return null
  if (b.items.length < 2 || b.sizes.length !== b.items.length) return null
  if (!b.sizes.every((s) => typeof s === 'number' && s > 0)) return null
  const sizes = b.sizes as number[]
  if (Math.abs(sum(sizes) - 1) > 0.001) return null
  const items = b.items.map(asBox)
  return items.every((item) => item !== null) ? joined(b.dir, items, sizes) : null
}

/** `x`, read back from the browser's storage, as a layout; `null` when any of it is not right. */
export function readLayout(x: unknown): Layout | null {
  const l = fieldsOf(x)
  const root = asBox(l?.root)
  if (l === null || root === null) return null
  const parts = partsIn(root)
  if (parts.length > 1 && parts.some((p) => p.tabs.length === 0)) return null
  const ids = parts.map((p) => p.id)
  const keys = parts.flatMap((p) => p.tabs.map(tabKey))
  if (new Set(ids).size < ids.length || new Set(keys).size < keys.length) return null
  return isText(l.current) && ids.includes(l.current) ? { root, current: l.current } : null
}
