// The main area split into parts, in the whole app (PRD-42): where each part is drawn, its own tab
// bar, which part is the current one, the narrow screen, the focus as a part goes, and the lines
// between the parts.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { eventsState } from '../src/events'
import { resetDrafts } from '../src/files/edit/drafts'
import { editOf } from '../src/files/edit/edits'
import { session } from '../src/session'
import { becomeMain, decideMe } from '../src/windows/me'
import { stopMessages } from '../src/windows/messages'
import { mainMinWidth } from '../src/workspace/sides'
import {
  activeTab,
  closeTab,
  currentPart,
  layout,
  moveTab,
  openSession,
  restoreLayout,
  setTabsStart,
  showTab,
  tabKey,
  usePart,
} from '../src/workspace/tabs'
import { fakeFile } from './edit-helpers'
import { arrive, fakeBrowser } from './edit-windows-helpers'
import { answer, router, settle, useFakeCore, wrapper } from './harness'
import {
  all,
  boxes,
  boxOf,
  buttonOf,
  click,
  closerOf,
  column,
  contentOf,
  conversation,
  file,
  names,
  part,
  placeOf,
  places,
  reload,
  resizeMain,
  row,
  setMain,
  setWindow,
  start,
  tabsOf,
  useSplitApp,
  windowWide,
} from './split-helpers'

useFakeCore()
useSplitApp()

const S1 = conversation('S1')
const S2 = conversation('S2')
const S3 = conversation('S3')
const S4 = conversation('S4')

const has = (name: string) => all(name).length > 0
const path = () => router.currentRoute.value.path
const currentIn = (id: string) =>
  tabsOf(id)
    .filter((b) => b.getAttribute('aria-current') === 'page')
    .map((b) => b.dataset.key)
/** Where the page draws each part. */
const drawn = () => Object.fromEntries(boxes().map((id) => [id, placeOf(boxOf(id!))]))

describe('the least width of the main area (V2)', () => {
  it.each([
    ['one part', part('a1', S1), 480],
    ['two side by side', row(part('a1', S1), part('a2', S2)), 640],
    ['three side by side', row(part('a1', S1), part('a2', S2), part('a3', S3)), 960],
    ['two above each other', column(part('a1', S1), part('a2', S2)), 320],
  ])('of %s', (_, root, width) => {
    restoreLayout({ root, current: 'a1' })
    expect(mainMinWidth()).toBe(width)
  })

  it('makes the files panel, then the sidebar, give way to the parts', async () => {
    setWindow(1000)
    await start(part('a1', S1, S2))
    const cols = () =>
      wrapper.get('[data-test=sidebar]').element.parentElement!.style.getPropertyValue('--rail-cols')
    expect(cols()).toBe('280px minmax(0,1fr)')
    // 720 px are left: enough for two, not for three.
    moveTab(tabKey(S2), { part: 'a1', side: 'right' })
    await settle()
    expect(cols()).toBe('280px minmax(0,1fr)')
    restoreLayout({ root: row(part('a1', S1), part('a2', S2), part('a3', S3)), current: 'a1' })
    await settle()
    expect(cols()).toBe('minmax(0,1fr)')
  })
})

describe('the parts on the page (V4)', () => {
  it('are where the tree puts them, each with its tabs and its content', async () => {
    await start(row(part('a1', S1), column(part('a2', S2), part('a3', S3, S4))))
    const half = { width: 600, height: 400 }
    expect(drawn()).toEqual({
      a1: { x: 0, y: 0, width: 600, height: 800 },
      a2: { x: 600, y: 0, ...half },
      a3: { x: 600, y: 400, ...half },
    })
    expect(['a1', 'a2', 'a3'].map((id) => tabsOf(id).length)).toEqual([1, 1, 2])
    for (const [id, says] of [['a1', 'S1'], ['a2', 'S2'], ['a3', 'S3']] as const) {
      expect(all('items', contentOf(id)).map((e) => e.textContent)).toEqual([`says ${says}`])
    }

    await resizeMain(900, 500)
    expect(drawn()).toEqual(places())
    expect(drawn().a3).toEqual({ x: 450, y: 250, width: 450, height: 250 })
    // Smaller than what they need: all of them shrink, and none goes.
    await resizeMain(320, 200)
    expect(drawn()).toEqual(places())
    expect(drawn().a2).toEqual({ x: 160, y: 0, width: 160, height: 100 })
  })

  it('one part fills the main area, also before that has a size', async () => {
    setMain(0, 0)
    await start(part('a1', S1))
    expect(boxOf('a1').style.width).toBe('')
    expect(boxOf('a1').style.inset).toBe('0px')
  })
})

describe('the parts nothing happened to (V5)', () => {
  /** Every element put in or taken out of the page while `change` is made, but for `made`. */
  async function movedBy(kept: Element[], change: () => void) {
    const seen: Node[] = []
    const watcher = new MutationObserver((records) => {
      for (const r of records) seen.push(...r.addedNodes, ...r.removedNodes)
    })
    watcher.observe(all('parts')[0]!, { childList: true, subtree: true })
    change()
    await settle()
    watcher.disconnect()
    return kept.filter((el) => seen.some((n) => n.contains(el)))
  }

  it('are the same elements, their frames too, never taken out of the page', async () => {
    await start(row(part('a1', S1), part('a2', S2, S3)))
    const frames = ['a1', 'a2'].map((id) => {
      const frame = document.createElement('iframe')
      all('items', contentOf(id))[0]!.append(frame)
      return frame
    })
    const [one, two] = ['a1', 'a2'].map(boxOf) as [HTMLElement, HTMLElement]
    const kept = [one, two, ...frames]

    // A third part, on the left of both; then one between them.
    expect(await movedBy(kept, () => moveTab(tabKey(S3), { part: 'a1', side: 'left' }))).toEqual([])
    const third = currentPart.value
    expect(boxes()).toEqual(['a1', 'a2', third])
    expect(placeOf(boxOf(third)).x).toBe(0)
    expect(await movedBy(kept, () => openSession('local', 'S4'))).toEqual([])
    const split = () => moveTab(tabKey(S4), { part: 'a1', side: 'right' })
    expect(await movedBy(kept, split)).toEqual([])
    const fourth = currentPart.value
    expect(boxes()).toEqual(['a1', 'a2', third, fourth])

    expect(await movedBy(kept, () => void closeTab(tabKey(S3)))).toEqual([])
    expect(boxes()).toEqual(['a1', 'a2', fourth])
    // The first of them goes: the rest stays.
    expect(await movedBy([two, frames[1]!], () => void closeTab(tabKey(S1)))).toEqual([])
    expect(boxes()).toEqual(['a2', fourth])
    expect(boxOf('a2')).toBe(two)
    expect(two.contains(frames[1]!)).toBe(true)
  })
})

describe('the tab bar of a part (V6)', () => {
  it('goes to, closes and orders the tabs of its own part only', async () => {
    await start(row(part('a1', S1, S2), part('a2', S3, S4)))
    await click(buttonOf(S4))
    expect(currentIn('a1')).toEqual([tabKey(S1)])
    expect(currentIn('a2')).toEqual([tabKey(S4)])
    expect(path()).toBe('/sessions/S4')

    buttonOf(S4).dispatchEvent(new Event('dragstart'))
    buttonOf(S3).parentElement!.dispatchEvent(new Event('drop'))
    await settle()
    expect(names()).toEqual({ a1: ['S1', 'S2'], a2: ['S4', 'S3'] })

    closerOf(S2).click()
    await settle()
    expect(names()).toEqual({ a1: ['S1'], a2: ['S4', 'S3'] })
    expect(currentIn('a2')).toEqual([tabKey(S4)])
  })

  it('lists its own tabs under "⋯"', async () => {
    await start(row(part('a1', S1, S2), part('a2', S3)))
    const rows = (id: string) => all('tab-list-item', boxOf(id)).map((r) => r.textContent)
    expect(rows('a1')).toEqual(['Title S1', 'Title S2'])
    expect(rows('a2')).toEqual(['Title S3'])
    await click(all('all-tabs', boxOf('a1'))[0]!)
    await click(all('tab-list-item', boxOf('a1'))[1]!)
    expect(currentIn('a1')).toEqual([tabKey(S2)])
    expect(currentPart.value).toBe('a1')
  })

  it('goes with the last of its tabs, and the part beside it takes its place', async () => {
    await start(row(part('a1', S1), part('a2', S2)))
    await click(closerOf(S2))
    expect(boxes()).toEqual(['a1'])
    expect(boxOf('a1').style.width).toBe('')
    expect(path()).toBe('/sessions/S1')
    // The only part stays, empty.
    await click(closerOf(S1))
    expect(boxes()).toEqual(['a1'])
    expect(has('tab')).toBe(false)
  })
})

describe('a tab bar that gets narrower', () => {
  it('keeps its current tab in view', async () => {
    await start(row(part('a1', S1, S3), part('a2', S2)))
    const shown: (string | undefined)[] = []
    vi.spyOn(Element.prototype, 'scrollIntoView').mockImplementation(function (this: Element) {
      shown.push((this as HTMLElement).dataset.key)
    })
    await resizeMain(700, 800)
    expect(shown).toEqual([tabKey(S1), tabKey(S2)])
  })
})

describe('the current part (V7, V8)', () => {
  const marks = () =>
    all('tab-bar').flatMap((bar) => {
      const id = bar.closest<HTMLElement>('[data-part-box]')!.dataset.partBox
      return bar.hasAttribute('data-current-part') ? [id] : []
    })
  const accented = () =>
    all('tab').flatMap((b) =>
      b.parentElement!.className.includes('var(--accent)') ? [b.dataset.key] : [],
    )

  it('is the one pressed or focused, and the address follows, once', async () => {
    await start(row(part('a1', S1), part('a2', S2)))
    const replace = vi.spyOn(router, 'replace')
    const push = vi.spyOn(router, 'push')
    const target = all('items', contentOf('a2'))[0]!
    target.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
    contentOf('a2').focus()
    await settle()
    expect(currentPart.value).toBe('a2')
    expect(path()).toBe('/sessions/S2')
    expect(replace).toHaveBeenCalledTimes(1)
    expect(push).not.toHaveBeenCalled()
    // What was pressed is still there for the click.
    expect(target.isConnected).toBe(true)

    contentOf('a1').focus()
    await settle()
    expect(currentPart.value).toBe('a1')
    expect(path()).toBe('/sessions/S1')
  })

  it('a tab clicked in another part: going back leads where the user was', async () => {
    await start(row(part('a1', S1), part('a2', S2, S3)))
    const press = (type: string) =>
      buttonOf(S3).dispatchEvent(new MouseEvent(type, { bubbles: true }))
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      press('pointerdown')
      await settle()
      expect(currentPart.value).toBe('a2')
      expect(path()).toBe('/sessions/S1')
      press('pointerup')
      // With touch the click comes later.
      await vi.advanceTimersByTimeAsync(200)
      await settle()
      expect(path()).toBe('/sessions/S1')
      press('click')
      await vi.advanceTimersByTimeAsync(1000)
      await settle()
      expect(path()).toBe('/sessions/S3')
    } finally {
      vi.useRealTimers()
    }
    router.back()
    await settle()
    expect(path()).toBe('/sessions/S1')
    expect(currentPart.value).toBe('a1')
  })

  it.each(['pointerup', 'pointercancel'])('a tab pressed but not clicked (%s): the address follows its part', async (type) => {
    await start(row(part('a1', S1), part('a2', S2, S3)))
    buttonOf(S3).dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
    buttonOf(S3).dispatchEvent(new MouseEvent(type, { bubbles: true }))
    await vi.waitFor(() => expect(path()).toBe('/sessions/S2'))
    expect(currentPart.value).toBe('a2')
  })

  it('is the one whose frame was pressed, also from one frame to another', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    try {
      await start(row(part('a1', S1), part('a2', S2), part('a3', S3)))
      const frameIn = (id: string) => {
        const frame = document.createElement('iframe')
        contentOf(id).append(frame)
        // The browser tells the page around it nothing but the window's `blur`.
        const quiet = (e: Event) => e.stopImmediatePropagation()
        frame.addEventListener('focusin', quiet)
        return frame
      }
      const [two, three] = [frameIn('a2'), frameIn('a3')]
      two.focus()
      expect(document.activeElement).toBe(two)
      expect(currentPart.value).toBe('a1')
      window.dispatchEvent(new Event('blur'))
      expect(currentPart.value).toBe('a2')
      await settle()
      expect(path()).toBe('/sessions/S2')

      three.focus()
      vi.advanceTimersByTime(500)
      expect(currentPart.value).toBe('a3')
      // Another part made current meanwhile stays so.
      usePart('a1')
      vi.advanceTimersByTime(500)
      expect(currentPart.value).toBe('a1')
      window.dispatchEvent(new Event('focus'))
      two.focus()
      vi.advanceTimersByTime(500)
      expect(currentPart.value).toBe('a1')
    } finally {
      vi.useRealTimers()
    }
  })

  it('has its current tab marked in color, unless it is the only one', async () => {
    await start(row(part('a1', S1, S3), part('a2', S2)))
    expect(marks()).toEqual(['a1'])
    expect(accented()).toEqual([tabKey(S1)])
    usePart('a2')
    await settle()
    expect(marks()).toEqual(['a2'])
    expect(accented()).toEqual([tabKey(S2)])
    await click(closerOf(S2))
    expect(marks()).toEqual([])
    expect(accented()).toEqual([])
  })
})

describe('the buttons of the two sides (V9)', () => {
  const partsWith = (name: string) =>
    all(name).map((b) => b.closest<HTMLElement>('[data-part-box]')!.dataset.partBox)

  it('are once each, in the corners', async () => {
    setWindow(1400)
    await start(
      column(
        row(part('a4', S1), part('a2', S2), part('a3', S3)),
        part('a1', S4),
      ),
    )
    expect(partsWith('show-sidebar')).toEqual([])
    expect(partsWith('files-button')).toEqual(['a3'])
    await wrapper.get('[data-test=hide-sidebar]').trigger('click')
    expect(partsWith('show-sidebar')).toEqual(['a4'])
    const bar = all('tab-bar', boxOf('a4'))[0]!
    expect(bar.firstElementChild).toBe(all('show-sidebar')[0])
    const files = all('files-button')[0]!
    expect(all('tab-bar', boxOf('a3'))[0]!.contains(files)).toBe(true)
    expect(files.nextElementSibling).toBeNull()

    all('show-sidebar')[0]!.click()
    await settle()
    expect(has('show-sidebar')).toBe(false)
    expect(has('sidebar')).toBe(true)
  })

  it('are not there in a detached window', async () => {
    window.name = `alweice.${'a'.repeat(32)}.${'b'.repeat(32)}`
    await decideMe()
    try {
      await start(part('a1', S1, S2))
      openSession('local', 'S2')
      moveTab(tabKey(S2), { part: currentPart.value, side: 'right' })
      await settle()
      expect(boxes()).toHaveLength(2)
      expect(has('show-sidebar')).toBe(false)
      expect(has('files-button')).toBe(false)
    } finally {
      becomeMain(true)
      setTabsStart({ window: '' })
      stopMessages()
      window.name = ''
    }
  })
})

describe('a narrow screen (V10)', () => {
  it('has the current part alone, lists the tabs of all, and is split again once wide', async () => {
    await start(row(part('a1', S1, S3), part('a2', S2)))
    const divided = layout.value
    const at = drawn()
    const one = boxOf('a1')
    await windowWide(767)
    expect(boxes()).toEqual(['a1'])
    expect(boxOf('a1')).toBe(one)
    expect(one.style.width).toBe('')
    expect(has('tab-bar')).toBe(false)
    expect(wrapper.get('[data-test=narrow-bar]').isVisible()).toBe(true)
    expect(layout.value).toBe(divided)

    expect(all('tab-count')[0]!.textContent!.trim()).toBe('3')
    await click(all('tab-count')[0]!)
    expect(all('tab-list-item').map((r) => r.textContent)).toEqual([
      'Title S1',
      'Title S3',
      'Title S2',
    ])
    await click(all('tab-list-item')[2]!)
    expect(boxes()).toEqual(['a2'])
    expect(all('items').map((e) => e.textContent)).toEqual(['says S2'])
    expect(all('narrow-title')[0]!.textContent!.trim()).toBe('Title S2')

    await windowWide(1024)
    expect(drawn()).toEqual(at)
    expect(names()).toEqual({ a1: ['S1', 'S3'], a2: ['S2'] })
    expect(layout.value.root).toEqual(divided.root)
    expect(wrapper.get('[data-test=narrow-bar]').isVisible()).toBe(false)
  })
})

describe('the focus as a part goes (V11)', () => {
  it('goes to the current tab of the current part when it was in there', async () => {
    await start(row(part('a1', S1, S3), part('a2', S2), part('a3', S4)))
    contentOf('a3').focus()
    await settle()
    void closeTab(tabKey(S4))
    await settle()
    expect(currentPart.value).toBe('a1')
    expect(document.activeElement).toBe(buttonOf(S1))

    closerOf(S2).focus()
    closerOf(S2).click()
    await settle()
    expect(boxes()).toEqual(['a1'])
    expect(document.activeElement).toBe(buttonOf(S1))
  })

  it('goes to the content without any tab left', async () => {
    await start(part('a1', S1))
    closerOf(S1).focus()
    closerOf(S1).click()
    await settle()
    expect(document.activeElement).toBe(contentOf('a1'))
  })

  it('stays where it is elsewhere', async () => {
    await start(row(part('a1', S1), part('a2', S2)), 'a2', '/sessions/S2')
    const elsewhere = wrapper.get<HTMLElement>('[data-test=hide-sidebar]').element
    elsewhere.focus()
    void closeTab(tabKey(S2))
    await settle()
    expect(boxes()).toEqual(['a1'])
    expect(document.activeElement).toBe(elsewhere)
    // In the part that stays.
    openSession('local', 'S2')
    moveTab(tabKey(S2), { part: 'a1', side: 'right' })
    await settle()
    contentOf('a1').focus()
    void closeTab(tabKey(S2))
    await settle()
    expect(document.activeElement).toBe(contentOf('a1'))
  })
})

describe('the line between two parts (V12)', () => {
  const lines = () => all('part-divider')
  const now = (line: HTMLElement) => Number(line.getAttribute('aria-valuenow'))
  const captured: number[] = []
  beforeEach(() => {
    captured.length = 0
    // jsdom has no pointer capture.
    HTMLElement.prototype.setPointerCapture = (id) => void captured.push(id)
  })
  afterEach(() => {
    delete (HTMLElement.prototype as Partial<HTMLElement>).setPointerCapture
  })
  async function pointer(line: HTMLElement, type: string, clientX: number, clientY = 0) {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true, clientX, clientY })
    Object.defineProperty(e, 'pointerId', { value: 7 })
    line.dispatchEvent(e)
    await settle()
  }
  const key = async (line: HTMLElement, name: string) => {
    line.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true }))
    await settle()
  }

  it('is there between parts only, lying over their edges', async () => {
    await start(row(part('a1', S1), column(part('a2', S2), part('a3', S3))))
    expect(lines().map(placeOf)).toEqual([
      { x: 596, y: 0, width: 8, height: 800 },
      { x: 600, y: 396, width: 600, height: 8 },
    ])
    expect(lines().map((l) => [l.getAttribute('role'), l.getAttribute('aria-orientation')])).toEqual([
      ['separator', 'vertical'],
      ['separator', 'horizontal'],
    ])
    expect(lines().map(now)).toEqual([600, 400])
    await windowWide(700)
    expect(lines()).toEqual([])
    await windowWide(1024)
    void closeTab(tabKey(S2))
    void closeTab(tabKey(S3))
    await settle()
    expect(lines()).toEqual([])
  })

  it('dragged, both sides follow, down to 320 px wide', async () => {
    await start(row(part('a1', S1), part('a2', S2), part('a3', S3)))
    const [line] = lines() as [HTMLElement]
    expect(['min', 'now', 'max'].map((n) => line.getAttribute(`aria-value${n}`))).toEqual([
      '320',
      '400',
      '480',
    ])
    await pointer(line, 'pointerdown', 502)
    expect(captured).toEqual([7])
    await pointer(line, 'pointermove', 532)
    const widths = () => ['a1', 'a2', 'a3'].map((id) => Math.round(placeOf(boxOf(id)).width))
    expect(widths()).toEqual([430, 370, 400])
    await pointer(line, 'pointermove', 900)
    expect(widths()).toEqual([480, 320, 400])
    // The pointer has to come back to the line before the line follows again.
    await pointer(line, 'pointermove', 590)
    expect(widths()).toEqual([480, 320, 400])
    await pointer(line, 'pointermove', 100)
    expect(widths()).toEqual([320, 480, 400])
    await pointer(line, 'pointermove', 472)
    await pointer(line, 'pointerup', 472)
    await pointer(line, 'pointermove', 900)
    expect(widths()).toEqual([370, 430, 400])
    expect(document.body.className).toBe('')

    await reload()
    expect(widths()).toEqual([370, 430, 400])
  })

  it('stops at 200 px high, and what is above it goes by its own split', async () => {
    await start(row(part('a1', S1), column(part('a2', S2), part('a3', S3))))
    const line = lines()[1]!
    await pointer(line, 'pointerdown', 0, 450)
    await pointer(line, 'pointermove', 0, 9999)
    await pointer(line, 'pointerup', 0, 9999)
    expect(placeOf(boxOf('a2'))).toEqual({ x: 600, y: 0, width: 600, height: 600 })
    expect(placeOf(boxOf('a3'))).toEqual({ x: 600, y: 600, width: 600, height: 200 })
    expect(placeOf(boxOf('a1')).height).toBe(800)
  })

  it('moves 16 px with an arrow key along it', async () => {
    await start(row(part('a1', S1), column(part('a2', S2), part('a3', S3))))
    const [across, down] = lines() as [HTMLElement, HTMLElement]
    await key(across, 'ArrowRight')
    expect(now(across)).toBe(616)
    await key(across, 'ArrowLeft')
    await key(across, 'ArrowLeft')
    expect(now(across)).toBe(584)
    await key(across, 'ArrowUp')
    expect(now(across)).toBe(584)
    await key(down, 'ArrowUp')
    expect(now(down)).toBe(384)
    await key(down, 'ArrowDown')
    await key(down, 'ArrowRight')
    expect(now(down)).toBe(400)
  })
})

describe('the Hub cannot be reached (V21)', () => {
  const A = '/w/a.txt'
  beforeEach(() => fakeBrowser())
  afterEach(() => {
    wrapper.unmount()
    resetDrafts()
    eventsState.reconnecting = false
    vi.useRealTimers()
  })

  it('the page stays while any part on it is an editor, which says so itself', async () => {
    const text = fakeFile(A, 'ab')
    await start(row(part('a1', S1), part('a2', file(A))))
    await arrive()
    const doc = editOf('local', A)!
    expect(doc.state).not.toBeNull()
    expect(activeTab.value).toEqual(S1)

    eventsState.reconnecting = true
    await arrive()
    expect(has('reconnecting')).toBe(true)
    text.loseSaves('unwritten')
    answer('GET /api/auth/state', 'network-error')
    session.phase = 'unreachable'
    await arrive()
    expect(doc.notice).toEqual({ kind: 'no-hub' })
    expect(has('unreachable')).toBe(false)
    expect(boxes()).toEqual(['a1', 'a2'])
    expect(has('reconnecting')).toBe(false)

    // Not on the page: it says nothing to anybody.
    await windowWide(700)
    expect(has('unreachable')).toBe(true)
    await windowWide(1024)
    expect(has('unreachable')).toBe(false)
    showTab(tabKey(S1))
    void closeTab(tabKey(file(A)))
    await arrive()
    expect(has('unreachable')).toBe(true)
  })
})
