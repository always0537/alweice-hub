// The file lists on a narrow screen (PRD-43): one at a time, picked with the tabs on top.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { watch } from 'vue'
import { clipboard, setClipboard } from '../src/files/clipboard'
import { activePane, addPane, closePane, openFolderLink, showTab } from '../src/files/extraPanes'
import { paneNames } from '../src/files/paneNames'
import { MAIN, panes, setRoot, toggleExpanded } from '../src/files/panes'
import { PANES_KEY, PANES_LAST_KEY } from '../src/files/savedPanes'
import { folderOf, refreshFolder, resetTree } from '../src/files/tree'
import { openTransfers, transfersView } from '../src/files/transfersView'
import { closeTrash, openTrash } from '../src/files/trashView'
import { lockNow } from '../src/lock'
import { machinesState } from '../src/machines'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { ui } from '../src/ui'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { openFile } from '../src/workspace/tabs'
import { give, useAnyCore } from './any-core'
import {
  answer,
  lastSocket,
  later,
  open,
  sessionOf,
  setScreenWidth,
  settle,
  signOut,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { byTest, dir, file, hello, LIST, listOf, m1, page, topIcons } from './tree-helpers'

useFakeCore()
useAnyCore()

function setWidth(px: number) {
  setScreenWidth(px)
  Object.defineProperty(window, 'innerWidth', { value: px, configurable: true })
  window.dispatchEvent(new Event('resize'))
}

beforeEach(() => {
  setWidth(375)
  resetRightPanel()
  resetTree()
})
afterEach(() => {
  setClipboard(null)
  closeRightPanel()
  setWidth(1024)
})

const MANY = Array.from({ length: 200 }, (_, i) => file(`f${i}`))

/** The page loaded on a conversation in `/w/p`, the files panel open. */
async function start() {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', { cwd: '/w/p' })], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', 'pending')
  answer('GET /api/machines', { status: 200, body: { machines: [m1], configHosts: [] } })
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  for (const path of ['/w/p', '/w/x']) give(LIST(path), page(path, [dir('a'), ...MANY]))
  await open('/sessions/S1')
  openRightPanel()
  await settle()
  await hello()
}

/** Lists added at `paths`; their ids. */
async function add(...paths: string[]) {
  const ids = paths.map((path) => addPane({ machine: 'local', path }))
  await settle()
  return ids
}

const visible = (el: Element) => (el as HTMLElement).style.display !== 'none'
/** The lists on screen; the drawer is closed or the transfers cover them when there is none. */
const shown = () =>
  wrapper
    .findAll('[data-test=file-pane]')
    .filter((p) => visible(p.element) && visible(p.element.parentElement!))
    .map((p) => p.attributes('data-pane'))
const tabs = () => wrapper.findAll('[data-test=pane-tab]')
const tabTexts = () => tabs().map((t) => t.text())
const current = () =>
  tabs()
    .filter((t) => t.attributes('aria-selected') === 'true')
    .map((t) => t.attributes('data-pane'))
const tabOf = (id: string) => wrapper.get(`[data-test=pane-tab][data-pane="${id}"]`)
async function click(selector: string) {
  await wrapper.get(selector).trigger('click')
  await settle()
}
const go = (id: string) => click(`[data-test=pane-tab][data-pane="${id}"]`)
const closeList = (id: string) =>
  click(`[data-test=file-pane][data-pane="${id}"] [data-test=panel-close]`)

const treeOf = (id: string) => listOf(id).get('[data-test=tree]').element as HTMLElement
async function scrollTree(id: string, top: number) {
  treeOf(id).scrollTop = top
  treeOf(id).dispatchEvent(new Event('scroll'))
  await settle()
}
const firstDrawn = (id: string) => Number(listOf(id).get('[data-test=tree-row]').attributes('data-index'))

describe('the names (V1, V2)', () => {
  /** The names after the main list's, for lists at `places`: a path here, or `[machine, path]`. */
  function named(...places: (string | [string, string])[]) {
    const added = places.map((p, i) => {
      const [machine, root] = typeof p === 'string' ? ['local', p] : p
      return { id: `p${i + 1}`, location: { machine, root, expanded: [] } }
    })
    const main = { id: MAIN, location: { machine: 'local', root: '/w/reports', expanded: [] } }
    const [first, ...rest] = paneNames([main, ...added])
    expect(first).toBe('Main')
    return rest
  }
  function on(os: 'linux' | 'windows') {
    machinesState.localOs = os
    machinesState.list = [{ ...m1, name: 'office-pc' }]
  }

  it("are the folder's, with the folder above for two alike, and the other machine's name", () => {
    on('linux')
    expect(named('/w/reports')).toEqual(['reports'])
    expect(named('/w/project-a/src', '/w/project-b/src', '/w/docs')).toEqual([
      'project-a/src',
      'project-b/src',
      'docs',
    ])
    expect(named(['m1', '/r/reports'])).toEqual(['reports · office-pc'])
    expect(named('/w/reports', ['m1', '/w/reports'])).toEqual(['reports', 'reports · office-pc'])
    expect(named(['m1', '/a/src'], ['m1', '/b/src'])).toEqual([
      'a/src · office-pc',
      'b/src · office-pc',
    ])
    expect(named('/w/reports', '/w/reports')).toEqual(['reports', 'reports'])
    expect(named('/')).toEqual(['/'])
    on('windows')
    expect(named('D:\\')).toEqual(['D:\\'])
    expect(named('D:\\w\\reports', 'd:\\w\\reports\\')).toEqual(['reports', 'reports'])
  })

  it('go up until they differ, to the drive', () => {
    on('linux')
    expect(named('/x/a/src', '/y/a/src')).toEqual(['x/a/src', 'y/a/src'])
    expect(named('/a/src', '/x/a/src')).toEqual(['/a/src', 'x/a/src'])
    expect(named('/w/Main')).toEqual(['w/Main'])
    expect(named('/Main')).toEqual(['/Main'])
    expect(named(['m1', '/Main'])).toEqual(['Main · office-pc'])
    on('windows')
    expect(named('D:\\src', 'E:\\src')).toEqual(['D:/src', 'E:/src'])
  })
})

describe('going between them (V3)', () => {
  it('shows one at a time, each as it was left', async () => {
    await start()
    const [p1] = (await add('/w/x')) as [string]
    expect(shown()).toEqual([p1])
    const clip = { machine: 'local', op: 'move' as const, paths: ['/w/x/f1'] }
    setClipboard(clip)
    toggleExpanded(panes.extra[0]!, '/w/x/a')
    await settle()
    await scrollTree(p1, 2800)
    await go(MAIN)
    expect(shown()).toEqual([MAIN])
    expect(current()).toEqual([MAIN])
    // Hidden, a browser has it at the top.
    treeOf(p1).scrollTop = 0
    treeOf(p1).dispatchEvent(new Event('scroll'))
    await scrollTree(MAIN, 1400)
    await go(p1)
    expect(shown()).toEqual([p1])
    expect(treeOf(p1).scrollTop).toBe(2800)
    expect(firstDrawn(p1)).toBe(90)
    expect(panes.extra[0]!.location).toEqual({
      machine: 'local',
      root: '/w/x',
      expanded: ['/w/x/a'],
    })
    expect(clipboard.value).toBe(clip)

    // The main one too, though not pinned.
    treeOf(MAIN).scrollTop = 0
    treeOf(MAIN).dispatchEvent(new Event('scroll'))
    await go(MAIN)
    expect(treeOf(MAIN).scrollTop).toBe(1400)
    expect(panes.main.location?.root).toBe('/w/p')
  })

  const FIVE = Array.from({ length: 5 }, (_, i) => file(`e${i}`))
  const moreAbove = () => give(LIST('/w/x'), page('/w/x', [dir('a'), ...FIVE, ...MANY]))

  it.each(['left', 'opened anew', 'behind its Recently deleted too'])(
    'the same row on top after files came above it meanwhile: %s',
    async (how) => {
      give('GET /api/files/trash', { status: 200, body: { items: [] } })
      await start()
      const [p1] = (await add('/w/x')) as [string]
      await scrollTree(p1, 2800)
      const top = () => Math.ceil(treeOf(p1).scrollTop / 28)
      const nameAt = (i: number) =>
        listOf(p1).get(`[data-index="${i}"] [data-test=tree-name]`).text()
      const name = nameAt(top())
      if (how.startsWith('behind')) {
        openTrash(p1)
        await settle()
      }
      await go(MAIN)
      if (how === 'opened anew') {
        await click('[data-test=right-close]')
        await click('[data-test=narrow-files]')
      }
      treeOf(p1).scrollTop = 0
      moreAbove()
      await refreshFolder('local', '/w/x')
      await settle()
      await go(p1)
      closeTrash(p1)
      await settle()
      expect(treeOf(p1).scrollTop).toBe(2800 + 5 * 28)
      expect(nameAt(top())).toBe(name)
    },
  )

  it('the same row on top where the files come as its tab is pressed', async () => {
    await start()
    const [p1] = (await add('/w/x')) as [string]
    await scrollTree(p1, 2800)
    await go(MAIN)
    moreAbove()
    const stop = watch(
      () => folderOf('local', '/w/x'),
      () => showTab(p1),
      { flush: 'sync' },
    )
    await refreshFolder('local', '/w/x')
    stop()
    await settle()
    expect(shown()).toEqual([p1])
    expect(treeOf(p1).scrollTop).toBe(2800 + 5 * 28)
  })

  it('the same row on top where the tab was left while the folders were read after a lock', async () => {
    const PAGE = 2000
    const big = Array.from({ length: 2100 }, (_, i) => file(`b${i}`))
    const part = (offset: number) => {
      const p = page('/w/x/a', big.slice(offset, offset + PAGE), { parent: '/w/x' })
      return { ...p, body: { ...p.body, total: big.length, offset } }
    }
    for (const offset of [0, PAGE]) give(LIST('/w/x/a', offset), part(offset))
    answer('POST /api/unlock', { status: 204 })
    await start()
    const [p1] = (await add('/w/x')) as [string]
    toggleExpanded(panes.extra[0]!, '/w/x/a')
    await settle()
    await scrollTree(p1, (PAGE - 5) * 28)
    // `f10`, below the folder and its 2100 files.
    const top = (1 + 2100 + 10) * 28
    await scrollTree(p1, top)
    const second = later()
    give(LIST('/w/x/a', PAGE), second.reply)

    lockNow()
    await settle()
    await wrapper.get('[data-test=lock-password]').setValue('pw')
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    await settle()
    expect(shown()).toEqual([p1])
    await go(MAIN)
    second.give(part(PAGE))
    await settle()
    await go(p1)
    expect(treeOf(p1).scrollTop).toBe(top)
    expect(listOf(p1).get('[data-index="2111"] [data-test=tree-name]').text()).toBe('f10')
  })

  it('Recently deleted too, also with an item more in it meanwhile', async () => {
    const items = (n: number) => ({
      status: 200,
      body: {
        items: Array.from({ length: n }, (_, i) => ({
          id: `T${n - i}`,
          name: `T${n - i}`,
          original: `/w/x/T${n - i}`,
          kind: 'file',
          size: 1,
          at: 1,
          reason: 'deleted',
        })),
      },
    })
    give('GET /api/files/trash', items(200))
    await start()
    const [p1] = (await add('/w/x')) as [string]
    openTrash(p1)
    await settle()
    const list = byTest('trash-list').element as HTMLElement
    list.scrollTop = 5200
    list.dispatchEvent(new Event('scroll'))
    await go(MAIN)
    // As a browser has it without a layout.
    list.scrollTop = 0
    give('GET /api/files/trash', items(201))
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'files.trash',
      session: null,
      data: {},
    })
    await settle()
    list.scrollTop = 0
    await go(p1)
    expect(list.scrollTop).toBe(5252)
    const names = wrapper.findAll('[data-test=trash-name]').map((n) => n.text())
    // The row on top before, T100, is there again with those around it.
    expect(names[10]).toBe('T100')
  })

  it('with the arrows, Home and End, the focus going along', async () => {
    await start()
    const [p1, p2] = (await add('/w/x', '/w/y')) as [string, string]
    ;(tabOf(p2).element as HTMLElement).focus()
    for (const [key, to] of [
      ['ArrowLeft', p1],
      ['Home', MAIN],
      ['ArrowLeft', p2],
      ['ArrowRight', MAIN],
      ['End', p2],
    ] as const) {
      await wrapper.get(`[data-pane="${activePane.value}"][role=tab]`).trigger('keydown', { key })
      await settle()
      expect(shown()).toEqual([to])
      expect(document.activeElement).toBe(tabOf(to).element)
    }
    await tabOf(p2).trigger('keydown', { key: 'ArrowLeft', altKey: true })
    expect(shown()).toEqual([p2])
  })
})

describe('the tabs (V4)', () => {
  it('are there with the main list alone, Transfers and New panel on their right', async () => {
    await start()
    const bar = byTest('pane-tabs')
    expect(tabTexts()).toEqual(['Main'])
    expect(bar.get('[role=tablist]').attributes('aria-label')).toBe('Files')
    const buttons = () => bar.findAll('button').map((b) => b.attributes('data-test'))
    expect(buttons()).toEqual(['pane-tab', 'transfers-button', 'panel-new'])
    await add('/w/x')
    expect(tabTexts()).toEqual(['Main', 'x'])
    expect(buttons()).toEqual(['pane-tab', 'pane-tab', 'transfers-button', 'panel-new'])
    // Beside the tabs, not among them: always in view.
    expect(byTest('panel-new').element.closest('[role=tablist]')).toBe(null)
    for (const one of ['transfers-button', 'panel-new', 'panel-pin', 'panel-close']) {
      expect(wrapper.findAll(`[data-test=${one}]`)).toHaveLength(1)
    }
    expect(listOf(MAIN).find('[data-test=panel-pin]').exists()).toBe(true)
    expect(listOf(panes.extra[0]!.id).find('[data-test=panel-close]').exists()).toBe(true)
  })

  it('Transfers and New panel are icons there too, with a name and a tip', async () => {
    await start()
    for (const [one, name] of [
      ['transfers-button', 'Transfers'],
      ['panel-new', 'New panel'],
    ] as const) {
      const button = byTest('pane-tabs').get(`[data-test=${one}]`)
      expect(button.text()).toBe('')
      expect(button.find('svg').exists()).toBe(true)
      expect(button.attributes('aria-label')).toBe(name)
      expect(button.attributes('data-tip')).toBe(name)
    }
    const rows = listOf(MAIN).findAll('[data-test=panel-top-row]')
    expect(rows.map((row) => topIcons(row).map((b) => b.attributes('aria-label')))).toEqual([
      ['Pin this panel'],
      ['Up one level'],
      ['Places', 'Upload', 'Upload', 'New folder'],
    ])
  })
})

describe('New panel (V5)', () => {
  it('goes to the new one, its tab in view, the focus on its machine', async () => {
    await start()
    const strip = byTest('pane-tabs').get('[role=tablist]').element
    // Each tab 100px wide, 250px of them in view.
    const rects = HTMLElement.prototype.getBoundingClientRect
    HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
      const i = [...strip.children].indexOf(this)
      if (this === strip) return new DOMRect(0, 0, 250, 40)
      return i < 0 ? rects.call(this) : new DOMRect(i * 100 - strip.scrollLeft, 0, 100, 40)
    }
    try {
      for (const at of [0, 50, 150]) {
        await click('[data-test=panel-new]')
        const id = panes.extra.at(-1)!.id
        expect(shown()).toEqual([id])
        expect(document.activeElement).toBe(
          listOf(id).get('[data-test=panel-machine] button').element,
        )
        expect(strip.scrollLeft).toBe(at)
      }
      // Its folder changed, so its name and how wide its tab is.
      strip.scrollLeft = 100
      setRoot(panes.extra.at(-1)!, '/w/reports')
      await settle()
      expect(tabTexts().at(-1)).toBe('reports')
      expect(strip.scrollLeft).toBe(150)
      await go(MAIN)
      expect(strip.scrollLeft).toBe(0)
    } finally {
      HTMLElement.prototype.getBoundingClientRect = rects
    }
  })
})

it("a narrower strip keeps the current list's tab in view", async () => {
  const observed = new Map<Element, () => void>()
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(readonly report: () => void) {}
      observe(el: Element) {
        observed.set(el, this.report)
      }
      unobserve() {}
      disconnect() {}
    },
  )
  await start()
  const [p1] = (await add('/w/x')) as [string]
  const strip = byTest('pane-tabs').get('[role=tablist]').element
  strip.getBoundingClientRect = () => new DOMRect(0, 0, 180, 40)
  tabOf(p1).element.getBoundingClientRect = () => new DOMRect(100 - strip.scrollLeft, 0, 100, 40)
  observed.get(strip)!()
  expect(strip.scrollLeft).toBe(20)
})

describe('Close panel (V6)', () => {
  const closeOf = (id: string) => listOf(id).get('[data-test=panel-close]').element

  it('goes to the one on its right, else on its left; the last one to Main', async () => {
    await start()
    const [p1, p2] = (await add('/w/x', '/w/y')) as [string, string]
    await go(p1)
    await closeList(p1)
    expect(shown()).toEqual([p2])
    expect(document.activeElement).toBe(closeOf(p2))

    const [p3] = (await add('/w/z')) as [string]
    await closeList(p3)
    expect(shown()).toEqual([p2])
    expect(document.activeElement).toBe(closeOf(p2))

    await closeList(p2)
    expect(shown()).toEqual([MAIN])
    expect(current()).toEqual([MAIN])
    expect(document.activeElement).toBe(byTest('panel-new').element)
  })

  it('another one closed changes nothing', async () => {
    await start()
    const [p1, p2] = (await add('/w/x', '/w/y')) as [string, string]
    closePane(p1)
    await settle()
    expect(shown()).toEqual([p2])
  })
})

describe('a folder link (V7)', () => {
  it('opens the drawer on a list there, or on the one that has it, lit', async () => {
    await start()
    const main = JSON.stringify(panes.main.location)
    for (const path of ['/w/x', '/w/y']) {
      closeRightPanel()
      await settle()
      openFolderLink('local', path)
      await settle()
      expect(ui.rightDrawer).toBe(true)
      expect(shown()).toEqual([panes.extra.at(-1)!.id])
    }
    const first = panes.extra[0]!.id
    openFolderLink('local', '/w/x')
    await settle()
    expect(panes.extra).toHaveLength(2)
    expect(shown()).toEqual([first])
    expect(listOf(first).attributes('data-flash')).toBe('true')
    expect(JSON.stringify(panes.main.location)).toBe(main)
  })
})

describe('the transfers (V8)', () => {
  it('cover the list and its top, not the tabs; Back finds the same tab', async () => {
    await start()
    const [p1] = (await add('/w/x', '/w/y')) as [string]
    await go(p1)
    // Opened with the focus nowhere, as by a tap on a phone.
    ;(document.activeElement as HTMLElement | null)?.blur()
    openTransfers()
    await settle()
    expect(shown()).toEqual([])
    expect(byTest('transfers').exists()).toBe(true)
    expect(tabs()).toHaveLength(3)
    await click('[data-test=transfers-back]')
    expect(shown()).toEqual([p1])
    expect(document.activeElement).toBe(
      listOf(p1).get('[data-test=tree-item][tabindex="0"]').element,
    )
  })

  it('a tab pressed closes them and goes there, the current one too', async () => {
    await start()
    const [p1] = (await add('/w/x')) as [string]
    for (const id of [MAIN, MAIN, p1]) {
      await click('[data-test=transfers-button]')
      expect(shown()).toEqual([])
      await go(id)
      expect(transfersView.open).toBe(false)
      expect(shown()).toEqual([id])
    }
  })

  it('with the main list alone, its top stays', async () => {
    await start()
    await click('[data-test=transfers-button]')
    expect(shown()).toEqual([MAIN])
    expect(listOf(MAIN).find('[data-test=transfers]').exists()).toBe(true)
    expect(listOf(MAIN).find('[data-test=panel-path]').exists()).toBe(true)
    await go(MAIN)
    expect(visible(treeOf(MAIN))).toBe(true)
  })
})

const saved = (...extra: unknown[]) => (active: unknown) =>
  JSON.stringify({ pinned: null, extra, active })
const at = (root: string, machine = 'local') => ({ machine, root, expanded: [], width: 280 })

/** The page loaded again: the storage stays, what the page knew goes. */
async function reload() {
  wrapper.unmount()
  resetSession()
  resetSessions()
  await start()
}

describe('the list shown last (V9)', () => {
  it('shows again after the drawer closed for a file, and after loading the page again', async () => {
    await start()
    const [p1] = (await add('/w/x', '/w/y')) as [string]
    await go(p1)
    openFile('local', '/w/x/f1')
    await settle()
    expect(ui.rightDrawer).toBe(false)
    await click('[data-test=narrow-files]')
    expect(shown()).toEqual([p1])

    const kept = saved(at('/w/x'), at('/w/y'))(1)
    expect(sessionStorage.getItem(PANES_KEY)).toBe(kept)
    expect(localStorage.getItem(PANES_LAST_KEY)).toBe(kept)
    await reload()
    expect(shown()).toEqual([panes.extra[0]!.id])
  })

  it('kept as no list there is: Main', async () => {
    for (const active of [3, -1, 1.5, '1', null, undefined]) {
      sessionStorage.setItem(PANES_KEY, saved(at('/w/x'), at('/w/y'))(active))
      await start()
      expect(panes.extra).toHaveLength(2)
      expect(shown(), String(active)).toEqual([MAIN])
      wrapper.unmount()
    }
  })

  it('is the same one where another kept cannot be read; Main when it is the one', async () => {
    const lists = saved(null, at('/w/x'), at('/w/y'))
    sessionStorage.setItem(PANES_KEY, lists(2))
    await start()
    expect(shown()).toEqual([panes.extra[0]!.id])
    wrapper.unmount()
    sessionStorage.setItem(PANES_KEY, lists(1))
    await start()
    expect(shown()).toEqual([MAIN])
  })

  it('signing out forgets it', async () => {
    answer('POST /api/auth/logout', { status: 204 })
    await start()
    await add('/w/x')
    await signOut()
    expect(activePane.value).toBe(MAIN)
    expect(sessionStorage.getItem(PANES_KEY)).toBe(null)
    expect(localStorage.getItem(PANES_LAST_KEY)).toBe(null)
  })
})

describe('between wide and narrow (V10)', () => {
  it('wide shows them all, without tabs; the one current closed there, narrow shows another', async () => {
    await start()
    const [p1, p2] = (await add('/w/x', '/w/y')) as [string, string]
    await go(p1)
    setWidth(1600)
    openRightPanel()
    await settle()
    expect(byTest('pane-tabs').exists()).toBe(false)
    expect(shown()).toEqual([MAIN, p1, p2])
    for (const one of ['transfers-button', 'panel-new']) {
      expect(wrapper.findAll(`[data-test=${one}]`)).toHaveLength(1)
      expect(listOf(MAIN).find(`[data-test=${one}]`).exists()).toBe(true)
    }
    // Added there, it does not become the one a narrow screen shows.
    const [p3] = (await add('/w/z')) as [string]
    expect(activePane.value).toBe(p1)
    await closeList(p1)
    expect(shown()).toEqual([MAIN, p2, p3])

    setWidth(375)
    openRightPanel()
    await settle()
    expect(shown()).toEqual([p2])
    expect(current()).toEqual([p2])
  })
})

describe('its machine removed (V11)', () => {
  it('the list shown closes as with Close panel; the focus stays', async () => {
    await start()
    const gone = addPane({ machine: 'm1', path: '/r' })
    const [stays] = (await add('/w/x')) as [string]
    await go(gone)
    const focused = byTest('right-close').element as HTMLElement
    focused.focus()
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.removed',
      session: null,
      data: { id: 'm1', name: 'B' },
    })
    await settle()
    expect(panes.extra.map((p) => p.id)).toEqual([stays])
    expect(shown()).toEqual([stays])
    expect(document.activeElement).toBe(focused)
  })
})
