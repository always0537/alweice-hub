// Dragging a tab in the split main area, in the whole app (PRD-42): what each place of a part does
// with it and says meanwhile, what stays as it was in the tab, the hooks for what comes from other
// windows, a tab's menu, and phones, tablets and detached windows.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { EditorView } from '@codemirror/view'
import type { Item } from '../src/api'
import { fileTabEntry } from '../src/files/fileTabs'
import { becomeMain, decideMe } from '../src/windows/me'
import { stopMessages } from '../src/windows/messages'
import { sideAt } from '../src/workspace/parts'
import {
  coverParts,
  draggedTab,
  dropTarget,
  endTabDrag,
  setTabDragHooks,
  TAB_TYPE,
  tabMenu,
} from '../src/workspace/tabDrag'
import {
  activeTab,
  currentPart,
  layout,
  moveTab,
  openFile,
  setTabsStart,
  type Tab,
  tabKey,
} from '../src/workspace/tabs'
import { settle, setTouchPrimary, useFakeCore } from './harness'
import { fakeFile } from './edit-helpers'
import { numbered } from './file-tab-helpers'
import {
  all,
  AT,
  boxes,
  boxOf,
  buttonOf,
  column,
  conversation,
  file,
  names,
  part,
  partIds,
  placeOf,
  places,
  reload,
  row,
  serveItems,
  setMain,
  setWindow,
  start,
  useSplitApp,
} from './split-helpers'
import { Carried, fire } from './tree-helpers'

useFakeCore()
useSplitApp()

const S1 = conversation('S1')
const S2 = conversation('S2')
const S3 = conversation('S3')
const S4 = conversation('S4')

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  // jsdom has none.
  vi.stubGlobal('DragEvent', class extends MouseEvent {})
})
afterEach(() => {
  endTabDrag(new DragEvent('dragend'))
  setTabDragHooks(null)
  coverParts(false)
  tabMenu.value = null
  vi.useRealTimers()
})

const covers = () => all('part-cover')
const marks = () => all('drop-mark').map(placeOf)
const areaOf = (id: string) => all('part-area', boxOf(id))[0]!
const barOf = (id: string) => all('tab-bar', boxOf(id))[0]!
const itemOf = (tab: Tab) => buttonOf(tab).parentElement!

/** The cover comes a moment after the start. */
const moment = async () => {
  await vi.advanceTimersByTimeAsync(0)
  await settle()
}
let carried = new Carried()
async function startDrag(tab: Tab) {
  carried = new Carried()
  const e = fire(buttonOf(tab), 'dragstart', carried)
  await moment()
  return e
}
/** The point `x`, `y` of the content of part `id`, as shares of its width and height. */
function pointIn(id: string, x: number, y: number) {
  const { left, top, width, height } = areaOf(id).getBoundingClientRect()
  return { clientX: left + width * x, clientY: top + height * y }
}
async function over(id: string, x: number, y: number) {
  const e = fire(covers().length > 0 ? all('part-cover', boxOf(id))[0]! : areaOf(id), 'dragover', carried, pointIn(id, x, y))
  await settle()
  return e
}
async function drop(id: string, x: number, y: number) {
  const e = fire(areaOf(id), 'drop', carried, pointIn(id, x, y))
  await settle()
  return e
}

describe('a tab over the content of a part (V13)', () => {
  const left = { x: 0, y: 0, width: 600, height: 800 }
  const right = { ...left, x: 600 }
  const top = { x: 0, y: 0, width: 1200, height: 400 }
  const bottom = { ...top, y: 400 }
  const whole = { x: 0, y: 0, width: 1200, height: 800 }

  it.each([
    ['left, 24%', 0.24, 0.5, left],
    ['left, 26%', 0.26, 0.5, whole],
    ['right, 24%', 0.76, 0.5, right],
    ['right, 26%', 0.74, 0.5, whole],
    ['top, 24%', 0.5, 0.24, top],
    ['top, 26%', 0.5, 0.26, whole],
    ['bottom, 24%', 0.5, 0.76, bottom],
    ['bottom, 26%', 0.5, 0.74, whole],
    ['the middle', 0.5, 0.5, whole],
    // 1200 px wide and 764 px high: 60 px from the left edge, 76 px from the top; then 120 and 38.
    ['a corner, nearer the left', 0.05, 0.1, left],
    ['a corner, nearer the top', 0.1, 0.05, top],
  ])('%s: in color where it goes', async (_, x, y, rect) => {
    await start(part('a1', S1, S2))
    await startDrag(S2)
    const e = await over('a1', x, y)
    expect(e.defaultPrevented).toBe(true)
    expect(marks()).toEqual([rect])
    await drop('a1', x, y)
    expect(marks()).toEqual([])
    if (rect === whole) {
      expect(names()).toEqual({ a1: ['S1', 'S2'] })
      return
    }
    expect(boxes()).toHaveLength(2)
    expect(names()[currentPart.value]).toEqual(['S2'])
    expect(placeOf(boxOf(currentPart.value))).toEqual(rect)
  })

  it('goes by the distance in px in a corner', () => {
    const wide = { x: 10, y: 10, width: 1000, height: 200 }
    expect(sideAt(wide, 110, 40)).toBe('top')
    expect(sideAt(wide, 30, 40)).toBe('left')
    expect(sideAt(wide, 990, 190)).toBe('right')
    expect(sideAt(wide, 510, 110)).toBeNull()
  })

  it('is in color where it will be also when the part it leaves goes', async () => {
    await start(row(part('a1', S1), part('a2', S2), part('a3', S3)))
    await startDrag(S1)
    await over('a2', 0.5, 0.9)
    const [mark] = marks()
    await drop('a2', 0.5, 0.9)
    expect(partIds()).toEqual(['a2', currentPart.value, 'a3'])
    expect(placeOf(boxOf(currentPart.value))).toEqual(mark)
    expect(places()[currentPart.value]).toEqual(mark)
  })
})

describe('a part too small to be split (V14)', () => {
  it.each([
    [639, 800, 0.1, 0.5, false],
    [639, 800, 0.9, 0.5, false],
    [640, 800, 0.1, 0.5, true],
    [1200, 399, 0.5, 0.1, false],
    [1200, 399, 0.5, 0.9, false],
    [1200, 400, 0.5, 0.9, true],
  ])('%i×%i, at %d, %d: split %s', async (width, height, x, y, splits) => {
    // The part is the left, or the upper, one of two; the tab comes from the other one.
    const isRow = height === 800
    setMain(isRow ? width * 2 : width, isRow ? height : height * 2)
    const parts = [part('a1', S1), part('a2', S2, S3)] as const
    await start(isRow ? row(...parts) : column(...parts))
    await startDrag(S3)
    await over('a1', x, y)
    const whole = { x: 0, y: 0, width, height }
    if (splits) expect(marks()).not.toEqual([whole])
    else expect(marks()).toEqual([whole])
    await drop('a1', x, y)
    expect(boxes()).toHaveLength(splits ? 3 : 2)
    if (!splits) expect(names()).toEqual({ a1: ['S1', 'S3'], a2: ['S2'] })
  })
})

describe('a tab over the tab bar of another part (V15)', () => {
  beforeEach(() => start(row(part('a1', S1, S2), part('a2', S3, S4))))

  it('on a tab: it takes its place', async () => {
    await startDrag(S3)
    expect(fire(itemOf(S2), 'dragover', carried).defaultPrevented).toBe(true)
    await settle()
    expect(dropTarget.value).toEqual({ part: 'a1', index: 1 })
    expect(itemOf(S2).className).toContain('bg-accent-tint')
    expect(marks()).toEqual([])
    fire(itemOf(S2), 'drop', carried)
    await settle()
    expect(names()).toEqual({ a1: ['S1', 'S3', 'S2'], a2: ['S4'] })
    expect(currentPart.value).toBe('a1')
    expect(activeTab.value).toEqual(S3)
    expect(itemOf(S2).className).not.toContain('bg-accent-tint')
  })

  it('on the empty rest of it: it goes last', async () => {
    await startDrag(S3)
    fire(barOf('a1'), 'dragover', carried)
    await settle()
    expect(barOf('a1').className).toContain('bg-accent-tint')
    fire(barOf('a1'), 'drop', carried)
    await settle()
    expect(names()).toEqual({ a1: ['S1', 'S2', 'S3'], a2: ['S4'] })
  })

  it('in the middle of the content: it goes on the right of the current tab', async () => {
    await startDrag(S3)
    await over('a1', 0.5, 0.5)
    await drop('a1', 0.5, 0.5)
    expect(names()).toEqual({ a1: ['S1', 'S3', 'S2'], a2: ['S4'] })
  })

  it('its own: it goes last there', async () => {
    await startDrag(S1)
    fire(barOf('a1'), 'drop', carried)
    await settle()
    expect(names()).toEqual({ a1: ['S2', 'S1'], a2: ['S3', 'S4'] })
  })
})

describe('the only tab of a part over that part (V16)', () => {
  it.each([
    ['the right edge', 0.9, 0.5],
    ['the bottom edge', 0.5, 0.9],
    ['the middle', 0.5, 0.5],
  ])('%s: nothing changes', async (_, x, y) => {
    await start(row(part('a1', S1), part('a2', S2)))
    const before = layout.value
    await startDrag(S1)
    await over('a1', x, y)
    expect(marks()).toEqual([{ x: 0, y: 0, width: 600, height: 800 }])
    await drop('a1', x, y)
    expect(layout.value).toBe(before)
    expect(covers()).toEqual([])
  })
})

describe('while a tab is dragged (V17)', () => {
  beforeEach(() => start(row(part('a1', S1, S3), part('a2', S2))))

  it('the content of every part is covered, a moment after the start', async () => {
    carried = new Carried()
    fire(buttonOf(S3), 'dragstart', carried)
    await Promise.resolve()
    expect(covers()).toEqual([])
    await moment()
    expect(covers().map((c) => c.parentElement)).toEqual([areaOf('a1'), areaOf('a2')])
    expect(carried.types).toEqual([TAB_TYPE])

    await over('a2', 0.9, 0.5)
    expect(marks()).toHaveLength(1)
    fire(buttonOf(S3), 'dragend', carried)
    await settle()
    expect(covers()).toEqual([])
    expect(marks()).toEqual([])
    expect(names()).toEqual({ a1: ['S1', 'S3'], a2: ['S2'] })
  })

  it('nothing is in color once the pointer left, nor covered once it was dropped', async () => {
    await startDrag(S3)
    await over('a2', 0.9, 0.5)
    const cover = all('part-cover', boxOf('a2'))[0]!
    // Only to something in it.
    fire(areaOf('a2'), 'dragleave', carried, { relatedTarget: cover })
    await settle()
    expect(marks()).toHaveLength(1)
    fire(areaOf('a2'), 'dragleave', carried, { relatedTarget: document.body })
    await settle()
    expect(marks()).toEqual([])
    await over('a2', 0.9, 0.5)
    await drop('a2', 0.9, 0.5)
    expect(covers()).toEqual([])
    expect(marks()).toEqual([])
  })

  it('dropped or let go too soon, it is not covered afterwards', async () => {
    fire(buttonOf(S3), 'dragstart', new Carried())
    fire(buttonOf(S3), 'dragend', new Carried())
    await moment()
    expect(covers()).toEqual([])
  })

  it('a tab that went meanwhile: the drag is over once the pointer moves', async () => {
    const end = vi.fn()
    setTabDragHooks({ end })
    await startDrag(S3)
    window.dispatchEvent(new Event('pointermove'))
    await settle()
    expect(covers()).toEqual([])
    expect(draggedTab.value).toBeNull()
    expect(end).toHaveBeenCalledTimes(1)
  })
})

describe('a tab that was moved (V18)', () => {
  it('has what was typed and opened in it, and its button the focus', async () => {
    await start(row(part('a1', S1, S3), part('a2', S2)))
    const step = (n: number) =>
      ({
        type: 'tool',
        title: `Run ${n}`,
        ok: true,
        kind: 'execute',
        target: `run ${n}`,
        input: null,
        output: 'fine',
        diff: null,
        truncated: false,
      }) as Item
    serveItems('S1', [{ type: 'user', text: 'go' }, step(1), step(2)])
    await reload()
    const input = () => all('chat-input', itemPart(S1))[0] as HTMLTextAreaElement
    const summary = () => all('group-summary', itemPart(S1))[0]!
    summary().click()
    input().value = 'not sent'
    input().dispatchEvent(new Event('input'))
    await settle()

    await startDrag(S1)
    await drop('a2', 0.5, 0.9)
    expect(names()[currentPart.value]).toEqual(['S1'])
    expect(input().value).toBe('not sent')
    expect(summary().getAttribute('aria-expanded')).toBe('true')
    expect(document.activeElement).toBe(buttonOf(S1))
  })

  it('a file is where it was scrolled to', async () => {
    const A = file('/w/a.txt')
    fakeFile('/w/a.txt', numbered(300))
    await start(row(part('a1', S1), part('a2', A, S2)))
    const editor = EditorView.findFromDOM(
      all('text-editor')[0]!.shadowRoot!.querySelector<HTMLElement>('.cm-content')!,
    )!
    // Measures the lines, which the place is worked out from.
    editor.lineBlockAtHeight(0)
    editor.scrollDOM.scrollTop = editor.lineBlockAt(editor.state.doc.line(101).from).top + 5
    await startDrag(A)
    await drop('a1', 0.5, 0.9)
    expect(names()[currentPart.value]).toEqual(['/w/a.txt'])
    expect(fileTabEntry('local', '/w/a.txt').scroll).toEqual({ line: 100, offset: 5 })
    expect(document.activeElement).toBe(buttonOf(A))
  })

  /** The part `tab` is in. */
  const itemPart = (tab: Tab) => buttonOf(tab).closest<HTMLElement>('[data-part-box]')!
})

describe('the hooks for other windows (V19)', () => {
  beforeEach(() => start(row(part('a1', S1, S3), part('a2', S2))))

  it('hear of the start and the end of every drag, once', async () => {
    const told: [string, string][] = []
    setTabDragHooks({
      start: (e, key) => told.push([e.type, key]),
      end: (e, key) => told.push([e.type, key]),
    })
    await startDrag(S3)
    fire(buttonOf(S3), 'dragend', carried)
    expect(told).toEqual([['dragstart', tabKey(S3)], ['dragend', tabKey(S3)]])
    told.length = 0
    await startDrag(S3)
    const button = buttonOf(S3)
    await drop('a2', 0.5, 0.5)
    fire(button, 'dragend', carried)
    expect(told).toEqual([['dragstart', tabKey(S3)], ['drop', tabKey(S3)]])
  })

  it('say whether what comes from outside is taken, and take it', async () => {
    const taken = vi.fn()
    const accepts = vi.fn(() => true)
    setTabDragHooks({ accepts, drop: taken })
    carried = new Carried()
    coverParts(true)
    await settle()
    expect(covers()).toHaveLength(2)
    expect((await over('a2', 0.5, 0.9)).defaultPrevented).toBe(true)
    expect(marks()).toEqual([{ x: 600, y: 400, width: 600, height: 400 }])
    const before = layout.value
    const e = await drop('a2', 0.5, 0.9)
    expect(taken).toHaveBeenCalledWith(e, { part: 'a2', side: 'bottom' })
    expect(e.defaultPrevented).toBe(true)
    fire(itemOf(S3), 'drop', carried)
    expect(taken.mock.calls[1]![1]).toEqual({ part: 'a1', index: 1 })
    expect(layout.value).toBe(before)
    expect(marks()).toEqual([])

    await over('a1', 0.5, 0.5)
    expect(marks()).toEqual([{ x: 0, y: 0, width: 600, height: 800 }])
    coverParts(false)
    await settle()
    expect(covers()).toEqual([])
    expect(marks()).toEqual([])
  })

  it.each([
    ['no hooks', null],
    ['a no', { accepts: () => false, drop: () => expect.unreachable() }],
  ])('%s: a file from the desktop is not taken, nor left to the browser to open', async (_, hooks) => {
    setTabDragHooks(hooks)
    carried = new Carried()
    carried.setData('Files', '')
    carried.dropEffect = 'copy'
    const before = layout.value
    for (const e of [
      await over('a2', 0.9, 0.5),
      await drop('a2', 0.9, 0.5),
      fire(itemOf(S3), 'dragover', carried),
      fire(itemOf(S3), 'drop', carried),
      fire(barOf('a1'), 'dragover', carried),
      fire(barOf('a1'), 'drop', carried),
    ]) {
      expect(e.defaultPrevented).toBe(true)
    }
    expect(carried.dropEffect).toBe('none')
    expect(marks()).toEqual([])
    expect(layout.value).toBe(before)

    // Over the layer for a tab of another window too.
    coverParts(true)
    await settle()
    expect((await over('a2', 0.5, 0.5)).defaultPrevented).toBe(true)
  })

  it('what is dragged into a field or an editor is left to it', async () => {
    fakeFile('/w/a.txt', 'one')
    openFile('local', '/w/a.txt')
    moveTab(tabKey(file('/w/a.txt')), { part: 'a2', side: 'bottom' })
    await settle()
    const editor = all('text-editor')[0]!.shadowRoot!.querySelector('.cm-content')!
    for (const type of ['Files', 'text/plain']) {
      carried = new Carried()
      carried.setData(type, '')
      carried.dropEffect = 'copy'
      // Files over the message being written are the conversation's to take (PRD-51).
      for (const el of type === 'Files' ? [editor] : [all('chat-input')[0]!, editor]) {
        const e = new MouseEvent('dragover', { bubbles: true, cancelable: true, composed: true })
        Object.defineProperty(e, 'dataTransfer', { value: carried })
        el.dispatchEvent(e)
        expect(e.defaultPrevented).toBe(false)
      }
      expect(carried.dropEffect).toBe('copy')
    }
  })

  it("a tab's menu is asked for with the mouse and the keyboard", () => {
    const menu = new MouseEvent('contextmenu', {
      bubbles: true,
      cancelable: true,
      clientX: 12,
      clientY: 34,
    })
    buttonOf(S3).dispatchEvent(menu)
    expect(tabMenu.value).toEqual({ key: tabKey(S3), x: 12, y: 34 })
    expect(menu.defaultPrevented).toBe(true)

    const press = (init: KeyboardEventInit) => {
      tabMenu.value = null
      const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
      buttonOf(S2).dispatchEvent(e)
      return e.defaultPrevented
    }
    const { left, bottom } = buttonOf(S2).getBoundingClientRect()
    expect(left).toBeGreaterThan(AT.x)
    for (const init of [{ key: 'ContextMenu' }, { key: 'F10', shiftKey: true }]) {
      expect(press(init)).toBe(true)
      expect(tabMenu.value).toEqual({ key: tabKey(S2), x: left, y: bottom })
    }
    expect(press({ key: 'F10' })).toBe(false)
    expect(tabMenu.value).toBeNull()
  })
})

describe('a phone or a tablet (V20)', () => {
  it('orders the tabs of a bar, and nothing else', async () => {
    setTouchPrimary(true)
    setWindow(1200)
    setTabDragHooks({ accepts: () => true, drop: () => expect.unreachable() })
    await start(part('a1', S1, S2))
    await startDrag(S1)
    expect(covers()).toEqual([])
    await over('a1', 0.9, 0.5)
    expect(carried.dropEffect).toBe('none')
    await drop('a1', 0.9, 0.5)
    expect(boxes()).toEqual(['a1'])
    expect(marks()).toEqual([])
    fire(itemOf(S2), 'drop', carried)
    await settle()
    expect(names()).toEqual({ a1: ['S2', 'S1'] })

    // From outside, neither on the content nor on the bar.
    coverParts(true)
    await settle()
    expect(covers()).toEqual([])
    carried = new Carried()
    fire(itemOf(S2), 'dragover', carried)
    expect(carried.dropEffect).toBe('none')
    expect(dropTarget.value).toBeNull()
    fire(itemOf(S2), 'drop', carried)

    const menu = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    buttonOf(S1).dispatchEvent(menu)
    expect(menu.defaultPrevented).toBe(false)
    expect(tabMenu.value).toBeNull()
  })
})

describe('a narrow window', () => {
  it('of a detached one is split as any other (V24)', async () => {
    window.name = `alweice.${'a'.repeat(32)}.${'b'.repeat(32)}`
    await decideMe()
    try {
      // As kept by this very window.
      setTabsStart({ window: '' })
      setWindow(700)
      setMain(700, 800)
      await start(part('a1', S1, S2))
      expect(all('narrow-bar')).toEqual([])
      expect(all('tab-bar')).toHaveLength(1)
      await startDrag(S2)
      await over('a1', 0.9, 0.5)
      await drop('a1', 0.9, 0.5)
      const made = currentPart.value
      expect(names()).toEqual({ a1: ['S1'], [made]: ['S2'] })
      expect(placeOf(boxOf('a1'))).toEqual({ x: 0, y: 0, width: 350, height: 800 })
      expect(placeOf(boxOf(made))).toEqual({ x: 350, y: 0, width: 350, height: 800 })
    } finally {
      becomeMain(true)
      stopMessages()
      setTabsStart({ window: '' })
      window.name = ''
    }
  })

  it('of a main one takes a tab from outside in its current part only', async () => {
    const taken = vi.fn()
    setTabDragHooks({ accepts: () => true, drop: taken })
    setWindow(700)
    setMain(700, 800)
    await start(row(part('a1', S1), part('a2', S2)))
    carried = new Carried()
    coverParts(true)
    await settle()
    await over('a1', 0.05, 0.5)
    expect(marks()).toEqual([{ x: 0, y: 0, width: 700, height: 800 }])
    await drop('a1', 0.05, 0.5)
    expect(taken.mock.calls[0]![1]).toEqual({ part: 'a1' })
  })
})
