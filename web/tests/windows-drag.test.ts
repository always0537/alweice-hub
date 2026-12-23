// Tabs dragged between Hub windows and out of them (PRD-42), in the whole app: what the window a tab
// is dragged from does, and what one it is dragged into does. That a real mouse carries it from one
// window to another is the browser's part.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { groupRecords, putRecord } from '../src/windows/records'
import { oneEmptyPart } from '../src/workspace/parts'
import { partsCovered } from '../src/workspace/tabDrag'
import { currentPart, layout, takeTab, tabKey } from '../src/workspace/tabs'
import { settle, useFakeCore, wrapper } from './harness'
import { all, boxOf, buttonOf, conversation, names, part, partIds, useSplitApp } from './split-helpers'
import { Carried, fire } from './tree-helpers'
import {
  G,
  ID,
  inWindow,
  open,
  OTHER,
  saidOf,
  say,
  stopWindow,
  useWindowApp,
  wait,
} from './window-app-helpers'

useFakeCore()
useSplitApp()
useWindowApp()

const S1 = conversation('S1')
const S2 = conversation('S2')
const S3 = conversation('S3')
const TYPE = `application/x-alweice-tab.${G}`

/** Where the window is on the screens, the browser's own bars with it. */
const FRAME = { screenX: 100, screenY: 50, outerWidth: 1200, outerHeight: 900 }
const SCREEN = { availLeft: 0, availTop: 0, width: 2560, height: 1440, isExtended: true }
beforeEach(async () => {
  vi.stubGlobal('DragEvent', class extends MouseEvent {})
  for (const [key, value] of Object.entries(FRAME)) vi.stubGlobal(key, value)
  vi.stubGlobal('screen', { ...SCREEN })
  await openApp()
})
const openApp = (id = 'main') => inWindow(id, part('a1', S1, S3), part('a2', S2))

const covered = () => partsCovered.value
let carried: Carried
async function startDrag(tab = S3) {
  carried = new Carried()
  fire(buttonOf(tab), 'dragstart', carried)
  await wait(0)
}
async function letGo(screenX: number, screenY: number, dropEffect = 'none', tab = S3) {
  carried.dropEffect = dropEffect
  fire(buttonOf(tab), 'dragend', carried, { screenX, screenY })
  await settle()
}

describe('let go outside of the window (V19)', () => {
  it.each([
    ['on its left', 99, 300],
    ['above it', 300, 49],
    ['on its right', 1301, 300],
    ['below it', 300, 951],
  ])('%s: a new window opens there, as big as this one, and asks for it', async (_, x, y) => {
    await startDrag()
    await letGo(x, y)
    expect(open).toHaveBeenCalledTimes(1)
    const [, name, features] = open.mock.calls[0] as string[]
    const { innerWidth, innerHeight } = window
    expect(features).toBe(`popup,left=${x},top=${y},width=${innerWidth},height=${innerHeight}`)
    expect(groupRecords().get(name!.split('.')[2]!)!.want).toMatchObject({ from: 'main', key: tabKey(S3) })
    expect(names()).toEqual({ a1: ['S1', 'S3'], a2: ['S2'] })
  })
})

describe('no new window opens (V20)', () => {
  it('when another window took it, or it is let go in this one', async () => {
    await startDrag()
    await letGo(2000, 300, 'move')
    for (const [x, y] of [
      [100, 50],
      [700, 400],
      [1300, 950],
    ] as const) {
      await startDrag()
      await letGo(x, y)
    }
    expect(open).not.toHaveBeenCalled()
  })

  it('when it was dropped in this window', async () => {
    await startDrag()
    const button = buttonOf(S3)
    carried.dropEffect = 'none'
    fire(buttonOf(S2).parentElement!, 'drop', carried, { screenX: 5000, screenY: 0 })
    fire(button, 'dragend', carried, { screenX: 5000, screenY: 0 })
    await settle()
    expect(names()).toEqual({ a1: ['S1'], a2: ['S3', 'S2'] })
    expect(open).not.toHaveBeenCalled()
  })

  it('when the tab went while it was dragged', async () => {
    await startDrag()
    takeTab(tabKey(S3))
    await settle()
    window.dispatchEvent(new Event('pointermove'))
    await settle()
    expect(open).not.toHaveBeenCalled()
    expect(saidOf('dragging').at(-1)).toMatchObject({ on: false })
  })

  it('when the browser blocks it: the tab stays, and it says so', async () => {
    open.mockReturnValue(null)
    await startDrag()
    await letGo(2000, 300)
    expect(names()).toEqual({ a1: ['S1', 'S3'], a2: ['S2'] })
    expect(all('toast')[0]!.textContent!.trim()).toBe(
      'Your browser blocked the new window. Allow pop-ups for this site, then try again.',
    )
  })
})

/** What a tab `key` of window `from` carries. */
function carry(data: unknown = { from: OTHER, key: 'k' }, type = TYPE) {
  carried = new Carried()
  carried.setData(type, typeof data === 'string' ? data : JSON.stringify(data))
}
const area = (id: string) => all('part-area', boxOf(id))[0]!
/** The middle of the bottom edge of part `id`. */
function bottomEdge(id: string) {
  const { left, width, bottom } = area(id).getBoundingClientRect()
  return { clientX: left + width / 2, clientY: bottom - 5 }
}
/** The other window sends S4 for what was asked last. */
const give = () =>
  say('pack', {
    to: 'main',
    nonce: saidOf('want').at(-1)!.nonce,
    pack: { v: 1, tab: conversation('S4') },
  })

describe('from another window of the group (V21)', () => {
  it('on an edge: the part is split once the tab is there', async () => {
    carry()
    expect(fire(area('a2'), 'dragover', carried, bottomEdge('a2')).defaultPrevented).toBe(true)
    await settle()
    expect(all('drop-mark')).toHaveLength(1)
    fire(area('a2'), 'drop', carried, bottomEdge('a2'))
    await settle()
    expect(saidOf('want')).toMatchObject([{ to: OTHER, from: 'main', key: 'k' }])
    expect(partIds()).toEqual(['a1', 'a2'])
    await give()
    expect(partIds()).toEqual(['a1', 'a2', currentPart.value])
    expect(names()[currentPart.value]).toEqual(['S4'])
    expect(saidOf('got')).toHaveLength(1)
    expect(document.activeElement).toBe(buttonOf(conversation('S4')))
  })

  it('on a tab: it takes its place', async () => {
    carry()
    fire(buttonOf(S3).parentElement!, 'drop', carried)
    await give()
    expect(names()).toEqual({ a1: ['S1', 'S4', 'S3'], a2: ['S2'] })
  })
})

describe('what is not taken (V22)', () => {
  it('a tab of another group', async () => {
    carry(undefined, `application/x-alweice-tab.${ID}`)
    fire(area('a2'), 'dragover', carried, bottomEdge('a2'))
    await settle()
    expect(carried.dropEffect).toBe('none')
    expect(all('drop-mark')).toEqual([])
    fire(area('a2'), 'drop', carried, bottomEdge('a2'))
    expect(saidOf('want')).toEqual([])
  })

  it.each([
    ['nothing', ''],
    ['no JSON', '{'],
    ['null', 'null'],
    ['no key', { from: OTHER }],
    ['a key that is none', { from: OTHER, key: 1 }],
    ['no window', { key: 'k' }],
    ['a window the group does not have', { from: ID, key: 'k' }],
    ['this window', { from: 'main', key: 'k' }],
  ])('%s', async (_, data) => {
    const { root } = layout.value
    carry(data)
    fire(area('a2'), 'drop', carried, bottomEdge('a2'))
    await settle()
    expect(saidOf('want')).toEqual([])
    expect(layout.value.root).toBe(root)
  })
})

describe('while a tab is dragged in another window (V23)', () => {
  it('the parts are covered until it says that it is over', async () => {
    await say('dragging', { on: true })
    expect(all('part-cover')).toHaveLength(2)
    await say('dragging', { on: false })
    expect(all('part-cover')).toEqual([])
  })

  it('or for 10 seconds without a word', async () => {
    await say('dragging', { on: true })
    await wait(9000)
    await say('dragging', { on: true })
    await wait(9900)
    expect(covered()).toBe(true)
    await wait(100)
    expect(covered()).toBe(false)
  })

  it('not for one of another group, or what is no answer', async () => {
    await say('dragging', { on: true, group: ID })
    await say('dragging', { on: 1 })
    expect(covered()).toBe(false)
  })

  it('this one says so, every 3 seconds, and once when it is over', async () => {
    const told = () => saidOf('dragging').map((m) => m.on)
    await startDrag()
    expect(JSON.parse(carried.data.get(TYPE)!)).toEqual({ from: 'main', key: tabKey(S3) })
    expect(told()).toEqual([true])
    await wait(6000)
    expect(told()).toEqual([true, true, true])
    await letGo(700, 400)
    await wait(6000)
    expect(told()).toEqual([true, true, true, false])
  })

  it('and when the tab is asked for: the browser may not tell the end of the drag then', async () => {
    await startDrag()
    await say('want', { to: 'main', from: OTHER, key: tabKey(S3), nonce: 'n1' })
    expect(names()).toEqual({ a1: ['S1'], a2: ['S2'] })
    expect(saidOf('dragging').map((m) => m.on)).toEqual([true, false])
  })
})

describe('another screen (V24)', () => {
  const details = vi.fn(() => Promise.reject(new DOMException('no', 'NotAllowedError')))
  beforeEach(() => {
    details.mockClear()
    vi.stubGlobal('getScreenDetails', details)
  })
  afterEach(() => {
    Reflect.deleteProperty(navigator, 'permissions')
  })
  const permission = { state: 'prompt' }
  /** The page is loaded in a browser that says `state` when asked; `null`: it does not know that. */
  async function loadWith(state: string | null, id = 'main') {
    wrapper.unmount()
    stopWindow()
    permission.state = state ?? ''
    const query = vi.fn(() => (state ? Promise.resolve(permission) : Promise.reject(new TypeError('no'))))
    Object.defineProperty(navigator, 'permissions', { value: { query }, configurable: true })
    await openApp(id)
    expect(query).toHaveBeenCalledExactlyOnceWith({ name: 'window-management' })
  }
  /** Another window of the group is at `x`. */
  const placeOther = (x: number, more: object = {}) =>
    putRecord(OTHER, {
      v: 1,
      at: 1,
      layout: oneEmptyPart('a1'),
      bounds: { x, y: 100, width: 800, height: 600 },
      ...more,
    })
  const press = () => document.body.click()

  it.each([
    ['granted', 'popup,left=3000,top=300,'],
    ['prompt', 'popup,left=130,top=80,'],
    ['denied', 'popup,left=130,top=80,'],
    [null, 'popup,left=130,top=80,'],
  ])('a tab let go there, %s', async (state, features) => {
    await loadWith(state)
    await startDrag()
    await letGo(3000, 300)
    expect(open.mock.calls[0]![2]).toContain(features)
  })

  it('a window is there: the next click asks, once', async () => {
    await loadWith('prompt')
    press()
    expect(details).not.toHaveBeenCalled()
    placeOther(3000)
    press()
    expect(details).toHaveBeenCalledTimes(1)
    await settle()
    press()
    expect(details).toHaveBeenCalledTimes(1)
  })

  it.each([
    ['the window is on this screen', () => placeOther(1700)],
    ['the window is closed', () => placeOther(3000, { left: 1 })],
    ['there is one screen only', () => vi.stubGlobal('screen', { ...SCREEN, isExtended: false })],
    ['it was allowed or refused', () => (permission.state = 'denied')],
  ])('%s: nothing is asked', async (_, change) => {
    await loadWith('prompt')
    placeOther(3000)
    change()
    press()
    expect(details).not.toHaveBeenCalled()
  })

  it('in a detached window nothing is asked', async () => {
    await loadWith('prompt', ID)
    placeOther(3000)
    press()
    expect(details).not.toHaveBeenCalled()
  })

  it('a browser that has none of this: nothing goes wrong', async () => {
    await loadWith(null)
    vi.stubGlobal('getScreenDetails', undefined)
    vi.stubGlobal('screen', { width: 2560, height: 1440 })
    placeOther(3000)
    press()
    await settle()
  })
})
