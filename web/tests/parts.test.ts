// The layout of the split main area (PRD-42): where the parts are, and what splitting, taking a
// tab out, moving a divider and reading a layout back give.
import { describe, expect, it } from 'vitest'
import {
  type Box,
  canSplit,
  changeParts,
  type Layout,
  minSize,
  oneEmptyPart,
  type PartBox,
  partsIn,
  readLayout,
  rectsOf,
  type SplitBox,
  tabKey,
  withCurrent,
  withDividerMoved,
  withoutTab,
  withPart,
  withTab,
} from '../src/workspace/parts'
import type { Tab } from '../src/workspace/tabs'

const tab = (id: string): Tab => ({ kind: 'session', machine: 'local', id })
const key = (id: string) => tabKey(tab(id))
/** A part with tabs named after it, the first one current. */
const part = (id: string, ...tabs: string[]): PartBox => {
  const names = tabs.length > 0 ? tabs : [`${id}-1`]
  return { kind: 'part', id, tabs: names.map(tab), active: key(names[0]!) }
}
const split = (dir: 'row' | 'column', sizes: number[], ...items: Box[]): SplitBox => ({
  kind: 'split',
  dir,
  items,
  sizes,
})
const row = (sizes: number[], ...items: Box[]) => split('row', sizes, ...items)
const column = (sizes: number[], ...items: Box[]) => split('column', sizes, ...items)
const last = (left: string[]) => left.at(-1)!

/** The parts' rectangles as `[x, y, width, height]`, rounded to a thousandth of a px. */
function rects(box: Box, width: number, height = 600) {
  const round = (n: number) => Math.round(n * 1000) / 1000
  const { parts } = rectsOf(box, { width, height })
  return [...parts.values()].map((r) => [r.x, r.y, r.width, r.height].map(round))
}
const widths = (box: Box, width: number) => rects(box, width).map((r) => r[2])

describe('where the parts are', () => {
  it('by their shares, a divider on each border (V1)', () => {
    const box = row([0.6, 0.4], part('a1'), column([0.5, 0.5], part('a2'), part('a3')))
    expect(rects(box, 1000)).toEqual([
      [0, 0, 600, 600],
      [600, 0, 400, 300],
      [600, 300, 400, 300],
    ])
    expect(rectsOf(box, { width: 1000, height: 600 }).dividers).toEqual([
      { path: [], index: 0, dir: 'row', rect: { x: 596, y: 0, width: 8, height: 600 } },
      { path: [1], index: 0, dir: 'column', rect: { x: 600, y: 296, width: 400, height: 8 } },
    ])
  })

  it('none under its smallest while there is room, the others giving way (V2)', () => {
    expect(widths(row([0.9, 0.1], part('a1'), part('a2')), 1000)).toEqual([680, 320])
    const three = row([0.8, 0.1, 0.1], part('a1'), part('a2'), part('a3'))
    expect(widths(three, 1200)).toEqual([560, 320, 320])
    // Raising the third takes the second below its smallest too.
    const chain = row([0.6, 0.3, 0.1], part('a1'), part('a2'), part('a3'))
    expect(widths(chain, 1100)).toEqual([460, 320, 320])
  })

  it('all of them smaller when there is no room for the smallest (V3)', () => {
    expect(widths(row([0.8, 0.2], part('a1'), part('a2')), 500)).toEqual([250, 250])
    const nested = row([0.5, 0.5], part('a1'), row([0.5, 0.5], part('a2'), part('a3')))
    expect(widths(nested, 480)).toEqual([160, 160, 160])
    const deep = column([0.99, 0.01], part('a1'), row([0.99, 0.01], part('a2'), part('a3')))
    for (const [, , w, h] of rects(deep, 30, 20)) {
      expect(w).toBeGreaterThan(0)
      expect(h).toBeGreaterThan(0)
    }
  })

  it('the smallest of a split is that of its parts together (V4)', () => {
    expect(minSize(part('a1'))).toEqual({ width: 320, height: 200 })
    expect(minSize(row([0.5, 0.5], part('a1'), part('a2')))).toEqual({ width: 640, height: 200 })
    const box = row([0.5, 0.5], part('a1'), column([0.5, 0.5], part('a2'), part('a3')))
    expect(minSize(box)).toEqual({ width: 640, height: 400 })
  })

  it('a part splits when both halves have room (V5)', () => {
    const rect = (width: number, height: number) => ({ x: 0, y: 0, width, height })
    for (const side of ['left', 'right'] as const) {
      expect(canSplit(rect(640, 1), side)).toBe(true)
      expect(canSplit(rect(639, 999), side)).toBe(false)
    }
    for (const side of ['top', 'bottom'] as const) {
      expect(canSplit(rect(1, 400), side)).toBe(true)
      expect(canSplit(rect(999, 399), side)).toBe(false)
    }
  })
})

describe('splitting and taking out (V6)', () => {
  const two: Layout = { root: row([0.5, 0.5], part('a1'), part('a2')), current: 'a2' }

  it('the same direction goes into the same split, another one makes a split', () => {
    const wide = withPart(two, tab('N'), 'a1', 'left', 'a3')
    expect(wide).toEqual({
      root: row([0.25, 0.25, 0.5], part('a3', 'N'), part('a1'), part('a2')),
      current: 'a3',
    })
    const right = withPart(two, tab('N'), 'a1', 'right', 'a3')
    expect(partsIn(right.root).map((p) => p.id)).toEqual(['a1', 'a3', 'a2'])
    expect(withPart(two, tab('N'), 'a1', 'top', 'a3').root).toEqual(
      row([0.5, 0.5], column([0.5, 0.5], part('a3', 'N'), part('a1')), part('a2')),
    )
    expect(withPart(two, tab('N'), 'a2', 'bottom', 'a3').root).toEqual(
      row([0.5, 0.5], part('a1'), column([0.5, 0.5], part('a2'), part('a3', 'N'))),
    )
  })

  it('a part left empty goes, the shares left growing to 1', () => {
    const three: Layout = {
      root: row([0.2, 0.3, 0.5], part('a1'), part('a2'), part('a3')),
      current: 'a3',
    }
    const left = withoutTab(three, key('a3-1'), last)
    expect(left.current).toBe('a2')
    const box = left.root as SplitBox
    expect(partsIn(box).map((p) => p.id)).toEqual(['a1', 'a2'])
    expect(box.sizes[0]).toBeCloseTo(0.4)
    expect(box.sizes[1]).toBeCloseTo(0.6)
    expect(withoutTab(left, key('a1-1'), last).root).toEqual(part('a2'))
  })

  it('a split left with one item becomes it, merged into one of its direction', () => {
    const inner = row([0.4, 0.6], part('a3'), part('a4'))
    const root = row([0.5, 0.5], part('a1'), column([0.5, 0.5], part('a2'), inner))
    const next = withoutTab({ root, current: 'a1' }, key('a2-1'), last)
    expect(next).toEqual({
      root: row([0.5, 0.2, 0.3], part('a1'), part('a3'), part('a4')),
      current: 'a1',
    })
  })

  it('a tab gives way to its right, else its left; the only part stays, empty', () => {
    const one: Layout = { root: part('a1', 'A', 'B', 'C'), current: 'a1' }
    const active = (l: Layout) => partsIn(l.root)[0]!.active
    const middle = withCurrent(one, key('B'))
    expect(active(withoutTab(middle, key('B'), last))).toBe(key('C'))
    expect(active(withoutTab(withCurrent(one, key('C')), key('C'), last))).toBe(key('B'))
    expect(active(withoutTab(middle, key('A'), last))).toBe(key('B'))
    const single: Layout = { root: part('a1', 'A'), current: 'a1' }
    expect(withoutTab(single, key('A'), last)).toEqual(oneEmptyPart('a1'))
    expect(withoutTab(one, key('nope'), last)).toBe(one)
  })
})

it('what does not change is the same object', () => {
  const layout: Layout = { root: row([0.5, 0.5], part('a1'), part('a2')), current: 'a1' }
  const next = withTab(layout, tab('N'), 'a2', 1)
  const items = (l: Layout) => (l.root as SplitBox).items
  expect(items(next)[0]).toBe(items(layout)[0])
  expect(next.current).toBe('a2')
  expect((items(next)[1] as PartBox).tabs).toEqual([tab('a2-1'), tab('N')])
  expect((items(layout)[1] as PartBox).tabs).toHaveLength(1)
  expect(changeParts(layout, (p) => p)).toBe(layout)
  expect(withCurrent(layout, key('a1-1'))).toBe(layout)
})

describe('moving a divider (V9)', () => {
  const size = { width: 1000, height: 600 }
  const sizesOf = (l: Layout) => (l.root as SplitBox).sizes
  const two: Layout = { root: row([0.5, 0.5], part('a1'), part('a2')), current: 'a1' }

  it('stops at the smallest on either side', () => {
    expect(sizesOf(withDividerMoved(two, [], 0, 100, size))).toEqual([0.6, 0.4])
    expect(widths(withDividerMoved(two, [], 0, 900, size).root, 1000)).toEqual([680, 320])
    expect(widths(withDividerMoved(two, [], 0, -900, size).root, 1000)).toEqual([320, 680])
  })

  it('moves only the two beside it, also when a third shows at its smallest', () => {
    const root = row([0.4, 0.5, 0.1], part('a1'), part('a2'), part('a3'))
    const wide = { width: 1400, height: 600 }
    expect(widths(root, 1400)).toEqual([480, 600, 320])
    const next = withDividerMoved({ root, current: 'a1' }, [], 0, 50, wide)
    expect(widths(next.root, 1400)).toEqual([530, 550, 320])
    const right = withDividerMoved({ root, current: 'a1' }, [], 1, -50, wide)
    expect(widths(right.root, 1400)).toEqual([480, 550, 370])
  })

  it('of a split inside another, by its path', () => {
    const root = row([0.5, 0.5], part('a1'), column([0.5, 0.5], part('a2'), part('a3')))
    const next = withDividerMoved({ root, current: 'a1' }, [1], 0, 60, size)
    expect(rects(next.root, 1000).map((r) => r[3])).toEqual([600, 360, 240])
    expect((next.root as SplitBox).items[0]).toBe(root.items[0])
  })

  it('does nothing without room, or where there is no divider', () => {
    expect(withDividerMoved(two, [], 0, 50, { width: 500, height: 600 })).toBe(two)
    expect(withDividerMoved(two, [], 1, 50, size)).toBe(two)
    expect(withDividerMoved(two, [0], 0, 50, size)).toBe(two)
    expect(withDividerMoved(two, [7], 0, 50, size)).toBe(two)
  })
})

describe('reading a layout back', () => {
  const file: Tab = { kind: 'file', machine: 'm1', path: 'C:\\a.md', line: 3, mode: 'edit' }
  const good = (): Layout => ({
    root: row([0.6, 0.4], part('a1', 'S1', 'S2'), {
      kind: 'part',
      id: 'a12',
      tabs: [file],
      active: tabKey(file),
    }),
    current: 'a12',
  })
  /** `good()` as it is stored, changed by `change`. */
  function stored(change: (l: any) => void = () => {}): unknown {
    const l = JSON.parse(JSON.stringify(good()))
    change(l)
    return l
  }
  const again = (l: Layout) => readLayout(JSON.parse(JSON.stringify(l)))

  it('gives the same one (V7)', () => {
    expect(again(good())).toEqual(good())
    expect(again(oneEmptyPart('a1'))).toEqual(oneEmptyPart('a1'))
    const thirds = [1 / 3, 1 / 3, 1 / 3]
    const three: Layout = { root: row(thirds, part('a1'), part('a2'), part('a3')), current: 'a1' }
    expect(again(three)).toEqual(three)
    const { mode: _, ...plain } = file
    const read = readLayout(stored((l) => (l.root.items[1].tabs[0].mode = 'both')))!
    expect(partsIn(read.root)[1]!.tabs).toEqual([plain])
  })

  it.each<[string, (l: any) => void]>([
    ['a kind not known', (l) => (l.root.kind = 'stack')],
    ['a direction not known', (l) => (l.root.dir = 'diagonal')],
    ['one item only', (l) => (l.root = { ...l.root, items: [l.root.items[0]], sizes: [1] })],
    ['a share missing', (l) => (l.root.sizes = [1])],
    ['a share of 0', (l) => (l.root.sizes = [1, 0])],
    ['a share below 0', (l) => (l.root.sizes = [1.5, -0.5])],
    ['a share that is no number', (l) => (l.root.sizes = [0.6, '0.4'])],
    ['shares that are not 1 together', (l) => (l.root.sizes = [0.6, 0.402])],
    ['a part twice', (l) => (l.root.items[1].id = 'a1')],
    ['an id not ours', (l) => (l.root.items[0].id = 5)],
    ['a tab twice', (l) => l.root.items[0].tabs.push(file)],
    ['a current tab not there', (l) => (l.root.items[0].active = key('S9'))],
    ['a current part not there', (l) => (l.current = 'a3')],
    ['a tab that is none', (l) => (l.root.items[0].tabs[1] = { kind: 'session', machine: 'local' })],
    ['an empty part in a split', (l) => Object.assign(l.root.items[0], { tabs: [], active: null })],
    ['no root', (l) => delete l.root],
  ])('not with %s (V8)', (_, change) => {
    expect(readLayout(stored(change))).toBeNull()
  })

  it('nor what is no object (V8)', () => {
    for (const x of [null, undefined, 5, 'layout', []]) expect(readLayout(x)).toBeNull()
  })
})
