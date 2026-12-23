// The files panel's state and the rule that keeps the main area wide enough (PRD-37): pure state
// and functions, no app mounted.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  fitLastList,
  fitLayout,
  fitLists,
  listsWidth,
  openRightPanel,
  resetRightPanel,
  rightPanel,
  type Side,
} from '../src/workspace/layout'
import { setDrawer, setRightDrawer, ui } from '../src/ui'

const setWidth = (value: number) =>
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })

beforeEach(() => {
  localStorage.clear()
  resetRightPanel()
  setDrawer(false)
  setRightDrawer(false)
})

afterEach(() => setWidth(1024))

describe('fitLayout', () => {
  const open = (width: number): Side => ({ open: true, width })
  const shut = (width: number): Side => ({ open: false, width })
  const rows: [number, Side, Side, 'left' | 'right' | null, Side, Side][] = [
    [1280, open(280), open(280), 'right', open(280), open(280)],
    [1024, open(280), open(280), 'right', shut(280), open(280)],
    [1024, open(280), open(280), 'left', open(280), shut(280)],
    [1000, open(280), open(280), null, open(280), shut(280)],
    [800, open(400), shut(280), null, shut(400), shut(280)],
    [800, open(400), shut(280), 'left', open(320), shut(280)],
    [1000, shut(280), open(480), 'right', shut(280), open(480)],
    [700, open(280), open(280), null, open(280), open(280)],
    [1600, shut(280), shut(280), null, shut(280), shut(280)],
  ]

  it.each(rows)('%i wide, %o and %o, %s changed', (w, left, right, changed, outL, outR) => {
    expect(fitLayout(w, left, right, changed, 480)).toEqual({ left: outL, right: outR })
  })

  it('leaves what it was given as it was', () => {
    const left = open(280)
    const right = open(280)
    fitLayout(1024, left, right, 'right', 480)
    expect(left).toEqual(open(280))
  })
})

describe('several file lists side by side (V1)', () => {
  const left: Side = { open: true, width: 280 }
  const gone: Side = { open: false, width: 280 }

  it.each([
    [1600, left, 560],
    [1200, left, 440],
    [1000, left, 240],
    [1000, gone, 520],
    [980, left, 220],
    // Below `NARROW_MAX`, where the panel is a drawer.
    [765, gone, 285],
  ])('%i wide, the sidebar %o: the panel is %i wide, and nothing closes', (w, side, width) => {
    expect(listsWidth(w, side, [280, 280], 480)).toBe(width)
    for (const changed of ['left', 'right', null] as const) {
      expect(fitLists(w, side, true, changed, 480)).toEqual({ left: side, open: true })
    }
  })

  it('closes a side once less than 220 is left', () => {
    expect(fitLists(979, left, true, null, 480)).toEqual({ left, open: false })
    expect(fitLists(979, left, true, 'left', 480)).toEqual({ left, open: false })
    expect(fitLists(979, left, true, 'right', 480)).toEqual({ left: gone, open: true })
  })

  it('leaves a narrow screen as it is', () => {
    expect(fitLists(767, left, true, null, 480)).toEqual({ left, open: true })
  })
})

describe('the last list beside the main one closed (V2)', () => {
  const left: Side = { open: true, width: 280 }
  const main = (width: number, open = true): Side => ({ open, width })

  it('narrows the main one just enough, the sidebar left open', () => {
    expect(fitLastList(1000, left, main(280), 480)).toEqual({ left, right: main(240) })
    expect(fitLastList(1600, left, main(280), 480)).toEqual({ left, right: main(280) })
  })

  it('closes the panel when 220 does not fit either', () => {
    expect(fitLastList(979, left, main(280), 480).left).toEqual(left)
    expect(fitLastList(979, left, main(280), 480).right.open).toBe(false)
  })

  it('leaves the width of a panel that is closed, or a drawer', () => {
    expect(fitLastList(767, left, main(280), 480)).toEqual({ left, right: main(280) })
    expect(fitLastList(1000, left, main(280, false), 480)).toEqual({ left, right: main(280, false) })
  })
})

describe('a main area split into parts, which need more than 480', () => {
  const open = (width: number): Side => ({ open: true, width })
  const shut = (width: number): Side => ({ open: false, width })

  it.each<[number, number, Side, Side, 'left' | 'right' | null, Side, Side]>([
    // Two parts side by side: the files panel goes first, then the sidebar.
    [640, 1200, open(280), open(280), null, open(280), open(280)],
    [640, 1199, open(280), open(280), null, open(280), shut(280)],
    [640, 920, open(280), shut(280), null, open(280), shut(280)],
    [640, 919, open(280), open(280), null, shut(280), shut(280)],
    [640, 1100, open(280), open(280), 'right', shut(280), open(280)],
    [640, 1100, open(280), open(280), 'left', open(280), shut(280)],
    // Not enough with the other side closed either: the one opened stays, as narrow as it gets.
    [640, 800, open(280), open(280), 'left', open(220), shut(280)],
    [640, 800, open(280), open(280), 'right', shut(280), open(220)],
    // Three.
    [960, 1300, open(280), open(280), null, open(280), shut(280)],
    [960, 1239, open(280), open(280), null, shut(280), shut(280)],
    [960, 1100, shut(280), open(280), 'right', shut(280), open(220)],
  ])('%i, in %i: %o and %o, %s changed (V1)', (mainMin, w, left, right, changed, outL, outR) => {
    expect(fitLayout(w, left, right, changed, mainMin)).toEqual({ left: outL, right: outR })
  })

  it('several file lists give way before a side closes (V3)', () => {
    const left = open(280)
    expect(listsWidth(1600, left, [280, 280], 640)).toBe(560)
    expect(listsWidth(1200, left, [280, 280], 640)).toBe(280)
    expect(listsWidth(1140, left, [280, 280], 640)).toBe(220)
    expect(fitLists(1140, left, true, null, 640)).toEqual({ left, open: true })
    expect(fitLists(1139, left, true, null, 640)).toEqual({ left, open: false })
    expect(fitLists(1139, left, true, 'right', 640)).toEqual({ left: shut(280), open: true })
    expect(fitLists(1460, left, true, null, 960)).toEqual({ left, open: true })
    expect(fitLists(1459, left, true, null, 960)).toEqual({ left, open: false })
  })

  it('the last list closed: the main one narrows before it closes', () => {
    const left = open(280)
    expect(fitLastList(1160, left, open(280), 640)).toEqual({ left, right: open(240) })
    expect(fitLastList(1139, left, open(280), 640).right.open).toBe(false)
  })
})

describe('the files panel is kept', () => {
  const saved = () => JSON.parse(localStorage.getItem('alweice-hub-right-panel') ?? 'null')

  it('starts closed and 280 wide, and is saved when changed', () => {
    expect({ ...rightPanel }).toEqual({ open: false, width: 280 })
    rightPanel.width = 300
    rightPanel.open = true
    expect(saved()).toEqual({ width: 300, open: true })
  })

  it('reads a width outside 220 to 480 back into it', () => {
    localStorage.setItem('alweice-hub-right-panel', JSON.stringify({ width: 900, open: true }))
    resetRightPanel()
    expect({ ...rightPanel }).toEqual({ open: true, width: 480 })
    localStorage.setItem('alweice-hub-right-panel', JSON.stringify({ width: 10, open: false }))
    resetRightPanel()
    expect({ ...rightPanel }).toEqual({ open: false, width: 220 })
  })

  it('starts from the default when what is kept is not JSON', () => {
    localStorage.setItem('alweice-hub-right-panel', '{not json')
    resetRightPanel()
    expect({ ...rightPanel }).toEqual({ open: false, width: 280 })
  })
})

describe('the two drawers', () => {
  it('never open together', () => {
    setDrawer(true)
    setRightDrawer(true)
    expect(ui.drawer).toBe(false)
    expect(ui.rightDrawer).toBe(true)
    setDrawer(true)
    expect(ui.rightDrawer).toBe(false)
    expect(ui.drawer).toBe(true)
  })

  it('opening the files panel on a narrow screen opens its drawer', () => {
    setWidth(375)
    openRightPanel()
    expect(ui.rightDrawer).toBe(true)
    expect(rightPanel.open).toBe(false)
  })

  it('opening the files panel on a wide screen opens the column', () => {
    setWidth(768)
    openRightPanel()
    expect(rightPanel.open).toBe(true)
    expect(ui.rightDrawer).toBe(false)
  })
})
