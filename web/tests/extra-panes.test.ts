// The file lists beside the main one (PRD-43 I7): added, closed, each with its own place and width.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { clipboard, setClipboard } from '../src/files/clipboard'
import {
  addPane,
  closePane,
  openFolderLink,
  paneWidth,
  setPaneWidth,
} from '../src/files/extraPanes'
import { retargetPath } from '../src/files/manage'
import type { PanelLocation } from '../src/files/panel'
import { panes, setMachine, setRoot, toggleExpanded } from '../src/files/panes'
import { pinMain, unpinMain } from '../src/files/pin'
import { PANES_KEY, PANES_LAST_KEY } from '../src/files/savedPanes'
import { folderOf, resetTree } from '../src/files/tree'
import { transfersView } from '../src/files/transfersView'
import { trashOpen } from '../src/files/trashView'
import { clearSelection, selection } from '../src/files/treeActions'
import { lockNow, lockState } from '../src/lock'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import {
  closeRightPanel,
  openRightPanel,
  resetRightPanel,
  rightPanel,
} from '../src/workspace/layout'
import { activeTab, openFile } from '../src/workspace/tabs'
import { give, kinds, useAnyCore } from './any-core'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  settle,
  signOut,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { byTest, dir, file, hello, LIST, listed, listOf, m1, page, topIcons } from './tree-helpers'

useFakeCore()
useAnyCore()

const setWidth = (value: number) => {
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })
  window.dispatchEvent(new Event('resize'))
}

beforeEach(() => {
  setWidth(1600)
  resetRightPanel()
  resetTree()
  clearSelection()
})
afterEach(() => {
  panes.extra = []
  setClipboard(null)
  closeRightPanel()
  setWidth(1024)
})

const LOCAL = [sessionOf('S1', { cwd: '/w/p' }), sessionOf('S2', { cwd: '/w/q' })]

function signedInWith(sessions: Session[] = LOCAL, machines: MachineView[] = [m1]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
}

/** The page loaded on S1's conversation, whose folder is `/w/p`, with the panel open. */
async function start() {
  signedInWith()
  await open('/sessions/S1')
  openRightPanel()
  await settle()
  await hello()
}

const loc = (root: string, expanded: string[] = [], machine = 'local'): PanelLocation => ({
  machine,
  root,
  expanded,
})
const ids = () => panes.extra.map((p) => p.id)
/** The added list at `i`, from the left. */
const extra = (i: number) => panes.extra[i]!
const drawn = () => wrapper.findAll('[data-test=file-pane]').map((p) => p.attributes('data-pane'))
const cols = () =>
  (byTest('sidebar').element.parentElement as HTMLElement).style.getPropertyValue('--rail-cols')
const machineButton = (id: string) => listOf(id).get('[data-test=panel-machine] button').element
async function press(id: string, test: string) {
  await listOf(id).get(`[data-test=${test}]`).trigger('click')
  await settle()
}
const newPanel = () => press('main', 'panel-new')
const recorded = () =>
  calls.filter((c) => c.method === 'POST' && c.path.endsWith('/api/files/roots')).length

describe('New panel (V4, V5)', () => {
  it('adds a list on the right, where the main one is, nothing open, the focus in it', async () => {
    await start()
    addPane({ machine: 'local', path: '/w/x' })
    toggleExpanded(panes.main, '/w/p/a')
    await settle()
    await newPanel()
    expect(extra(1).location).toEqual(loc('/w/p'))
    expect(drawn()).toEqual(['main', ...ids()])
    expect(extra(0).location).toEqual(loc('/w/x'))
    expect(paneWidth(extra(1).id)).toBe(280)
    expect(cols()).toBe('280px minmax(0,1fr) 840px')
    expect(document.activeElement).toBe(machineButton(extra(1).id))

    await router.push('/sessions/S2')
    await settle()
    expect(panes.main.location).toEqual(loc('/w/q'))
    expect(extra(1).location).toEqual(loc('/w/p'))
    expect(recorded()).toBe(0)
  })

  it('cannot be pressed while the main place is not known', async () => {
    const list = later()
    signedInWith()
    answer('GET /api/sessions', list.reply)
    await open('/sessions/S1')
    openRightPanel()
    await settle()
    const button = () => listOf('main').get('[data-test=panel-new]')
    expect(button().attributes('aria-label')).toBe('New panel')
    expect(button().attributes('aria-disabled')).toBe('true')
    await newPanel()
    expect(ids()).toEqual([])
    list.give({ status: 200, body: { sessions: LOCAL, seq: 0, run: 'R' } })
    await settle()
    expect(button().attributes()).not.toHaveProperty('aria-disabled')
  })

  it('can where the lists no longer fit: the panel stays as wide as there is room', async () => {
    await start()
    for (let i = 0; i < 5; i++) await newPanel()
    expect(ids()).toHaveLength(5)
    expect(cols()).toBe('280px minmax(0,1fr) 840px')
    setWidth(1200)
    await settle()
    expect(cols()).toBe('280px minmax(0,1fr) 440px')
  })
})

describe('each list is on its own (V6)', () => {
  it('moving one leaves the other', async () => {
    await start()
    await newPanel()
    const pane = extra(0)
    setMachine(pane, 'm1')
    setRoot(pane, '/r')
    toggleExpanded(pane, '/r/a')
    await settle()
    expect(panes.main.location).toEqual(loc('/w/p'))
    setRoot(panes.main, '/w')
    toggleExpanded(panes.main, '/w/p')
    await settle()
    expect(pane.location).toEqual(loc('/r', ['/r/a'], 'm1'))
  })

  it('its left edge changes its width alone, from 220 to 480; a double click resets it', async () => {
    await start()
    await newPanel()
    await newPanel()
    const [one, two] = ids() as [string, string]
    const widths = () => [rightPanel.width, paneWidth(one), paneWidth(two)]
    const handle = (id: string) => listOf(id).get('[role=separator]')
    expect(['main', one].map((id) => handle(id).attributes('data-test'))).toEqual([
      'right-resize',
      'pane-resize',
    ])
    const drag = async (id: string, by: number) => {
      const el = handle(id).element as HTMLElement
      el.setPointerCapture = () => {}
      const fire = (type: string, clientX: number) =>
        el.dispatchEvent(new MouseEvent(type, { clientX, button: 0, bubbles: true }))
      fire('pointerdown', 500)
      fire('pointermove', 500 + by)
      fire('pointerup', 500 + by)
      // Let go: nothing more is dragged.
      fire('pointermove', 0)
      await settle()
    }
    await drag(one, -40)
    expect(widths()).toEqual([280, 320, 280])
    expect(cols()).toBe('280px minmax(0,1fr) 840px')
    await drag('main', 30)
    expect(widths()).toEqual([250, 320, 280])
    await drag(one, -900)
    expect(widths()).toEqual([250, 480, 280])
    await drag(one, 900)
    expect(widths()).toEqual([250, 220, 280])
    await handle(two).trigger('keydown', { key: 'ArrowLeft' })
    expect(widths()).toEqual([250, 220, 296])
    await handle(one).trigger('dblclick')
    expect(widths()).toEqual([250, 280, 296])
    expect(handle(two).attributes('aria-valuenow')).toBe('296')
  })
})

describe('Close panel (V7, V8)', () => {
  it('gives the focus to the list on its right, else on its left, else New panel', async () => {
    await start()
    for (let i = 0; i < 3; i++) await newPanel()
    const [p1, p2, p3] = ids() as [string, string, string]
    const closeOf = (id: string) => listOf(id).get('[data-test=panel-close]').element
    await press(p2, 'panel-close')
    expect(drawn()).toEqual(['main', p1, p3])
    expect(document.activeElement).toBe(closeOf(p3))
    await press(p3, 'panel-close')
    expect(document.activeElement).toBe(closeOf(p1))
    await press(p1, 'panel-close')
    expect(drawn()).toEqual(['main'])
    expect(document.activeElement).toBe(byTest('panel-new').element)
    // An id is not used again.
    await newPanel()
    expect([p1, p2, p3]).not.toContain(ids()[0])
  })

  it('the last one closed narrows the main one to fit, and leaves the sidebar', async () => {
    setWidth(1000)
    await start()
    // Opening the panel alone closed the sidebar; with a list more, both fit.
    await newPanel()
    await wrapper.get('[data-test=show-sidebar]').trigger('click')
    await settle()
    expect(cols()).toBe('280px minmax(0,1fr) 240px')
    await press(ids()[0]!, 'panel-close')
    expect(cols()).toBe('280px minmax(0,1fr) 240px')
    expect(rightPanel.width).toBe(240)
  })

  it('takes its selection along; the clipboard and the folder another list shows stay', async () => {
    give(LIST('/w/p'), page('/w/p', [file('a.txt')], { parent: '/w' }))
    await start()
    await newPanel()
    const id = ids()[0]!
    const clip = { machine: 'local', op: 'copy' as const, paths: ['/w/p/a.txt'] }
    setClipboard(clip)
    await listOf(id).get('[data-test=tree-item]').trigger('click', { ctrlKey: true })
    await settle()
    expect(byTest('selection-bar').exists()).toBe(true)
    const reads = listed(LIST('/w/p'))
    await press(id, 'panel-close')
    expect(selection('local', id).value).toEqual([])
    expect(byTest('selection-bar').exists()).toBe(false)
    expect(clipboard.value).toBe(clip)
    expect(folderOf('local', '/w/p')?.status).toBe('ready')
    expect(listed(LIST('/w/p'))).toBe(reads)
  })

  it('drops an answer still on its way to it', async () => {
    await start()
    await newPanel()
    const slow = later()
    give('POST /api/files/stat', slow.reply)
    const field = listOf(ids()[0]!).get('[data-test=panel-path]')
    await field.setValue('/w/f')
    await field.trigger('keydown', { key: 'Enter' })
    closePane(ids()[0]!)
    slow.give({ status: 200, body: { items: [{ path: '/w/f', kind: 'file', mtime: 1 }] } })
    await settle()
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(recorded()).toBe(0)
  })
})

describe('the buttons of a list (V9)', () => {
  it('are its own, and those of all lists only on the main one', async () => {
    give(LIST('/w/p'), page('/w/p', [dir('a')], { parent: '/w' }))
    await start()
    await newPanel()
    const has = (id: string, selectors: string[]) =>
      selectors.map((s) => listOf(id).find(s).exists())
    const main = ['panel-pin', 'panel-new', 'transfers-button'].map((t) => `[data-test=${t}]`)
    const added = ['[data-test=panel-close]']
    const both = [
      '[data-test=panel-machine]',
      '[data-test=panel-places]',
      '[data-action=upload]',
      '[data-action=new-folder]',
      '[data-test=panel-path]',
    ]
    const id = ids()[0]!
    expect(has('main', [...main, ...added])).toEqual([true, true, true, false])
    expect(has(id, [...main, ...added])).toEqual([false, false, false, true])
    expect(has('main', both)).toEqual(both.map(() => true))
    expect(has(id, both)).toEqual(both.map(() => true))
    expect(listOf(id).get(added[0]!).attributes('aria-label')).toBe('Close panel')
  })

  it('are icons with a name and a tip, in three rows', async () => {
    give(LIST('/w/p'), page('/w/p', [dir('a')], { parent: '/w' }))
    await start()
    await newPanel()
    setClipboard({ machine: 'local', op: 'copy', paths: ['/w/x'] })
    await settle()
    const rowsOf = (id: string) => listOf(id).findAll('[data-test=panel-top-row]')
    const names = (id: string) =>
      rowsOf(id).map((row) => topIcons(row).map((b) => b.attributes('aria-label')))
    const root = ['Places', 'Upload', 'Upload', 'New folder', 'Paste']
    expect(names('main')).toEqual([
      ['Pin this panel', 'New panel'],
      ['Up one level'],
      [...root, 'Transfers'],
    ])
    expect(names(ids()[0]!)).toEqual([['Close panel'], ['Up one level'], root])
    for (const id of ['main', ids()[0]!]) {
      const buttons = rowsOf(id).flatMap(topIcons)
      for (const b of buttons) {
        expect(b.text()).toBe('')
        expect(b.attributes('data-tip')).toBe(b.attributes('aria-label'))
      }
      // Upload's arrow does the same as Upload.
      const icons = buttons.map((b) => b.get('svg').element.innerHTML)
      expect(new Set(icons).size).toBe(buttons.length)
    }
  })
})

const both = () => [sessionStorage.getItem(PANES_KEY), localStorage.getItem(PANES_LAST_KEY)]
const kept = (...extra: unknown[]) => JSON.stringify({ pinned: null, extra, active: 0 })
const places = () => panes.extra.map((p) => ({ ...p.location, width: paneWidth(p.id) }))

/** The page loaded again: the storage stays, what the page knew goes. */
async function reload() {
  wrapper.unmount()
  resetSession()
  resetSessions()
  resetRightPanel()
  await start()
}

async function lockAndUnlock() {
  lockNow()
  await settle()
  answer('POST /api/unlock', { status: 204 })
  await wrapper.get('[data-test=lock-password]').setValue('pw')
  await wrapper.get('[data-test=lock-screen] form').trigger('submit')
  await settle()
  expect(lockState.locked).toBe(false)
}

const MANY = Array.from({ length: 200 }, (_, i) => file(`f${i}`))
const treeOf = (id: string) => listOf(id).get('[data-test=tree]').element as HTMLElement
async function scrollTree(id: string, top: number) {
  treeOf(id).scrollTop = top
  treeOf(id).dispatchEvent(new Event('scroll'))
  await settle()
}

let seq = 0
async function machineEvent(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}

describe('kept for the window (V10, V11)', () => {
  const X = { ...loc('/w/x', ['/w/x/a']), width: 300 }
  const R = { ...loc('/r', [], 'm1'), width: 280 }

  async function two() {
    give(LIST('/w/x'), page('/w/x', [dir('a'), ...MANY]))
    await start()
    addPane({ machine: 'local', path: '/w/x' })
    addPane({ machine: 'm1', path: '/r' })
    toggleExpanded(extra(0), '/w/x/a')
    setPaneWidth(ids()[0]!, 300)
    await settle()
  }

  it('loaded again, the lists are as they were, from their top', async () => {
    await two()
    expect(both()).toEqual([kept(X, R), kept(X, R)])
    await scrollTree(ids()[0]!, 840)
    expect(extra(0).scrollTop).toBe(840)
    const before = ids()

    await reload()
    expect(places()).toEqual([X, R])
    expect(ids()).not.toEqual(before)
    expect(drawn()).toEqual(['main', ...ids()])
    expect(panes.extra.map((p) => p.scrollTop)).toEqual([0, 0])
    expect(treeOf(ids()[0]!).scrollTop).toBe(0)
  })

  it('back before the page is fitted: the window leaves room, so the sidebar stays', async () => {
    await two()
    setWidth(1000)
    await settle()
    expect(cols()).toBe('280px minmax(0,1fr) 240px')
    await reload()
    expect(cols()).toBe('280px minmax(0,1fr) 240px')
  })

  it('locking keeps them; signing out forgets them', async () => {
    answer('POST /api/auth/logout', { status: 204 })
    await two()
    await lockAndUnlock()
    expect(places()).toEqual([X, R])
    await signOut()
    expect(ids()).toEqual([])
    expect(both()).toEqual([null, null])
  })

  it('a new window starts from the last one changed, and is on its own from there', async () => {
    localStorage.setItem(PANES_LAST_KEY, kept(X, R))
    await start()
    expect(places()).toEqual([X, R])
    // The other window closes one.
    localStorage.setItem(PANES_LAST_KEY, kept(R))
    await reload()
    expect(places()).toEqual([X, R])
  })

  it('what cannot be read is left out, alone; a width goes back into 220 to 480', async () => {
    const { width: _, ...noWidth } = X
    sessionStorage.setItem(
      PANES_KEY,
      kept({ machine: 'local', width: 280 }, noWidth, { ...X, width: '300' }, null, X, {
        ...R,
        width: 9000,
      }, { ...R, width: 1 }),
    )
    await start()
    expect(places()).toEqual([X, { ...R, width: 480 }, { ...R, width: 220 }])
  })

  it('no list of lists is no lists', async () => {
    sessionStorage.setItem(PANES_KEY, JSON.stringify({ pinned: null, extra: { 0: X }, active: 0 }))
    await start()
    expect(ids()).toEqual([])
  })
})

describe('its machine and its folder (V12, V13)', () => {
  it('the machine removed: its lists close, the others and the focus stay', async () => {
    await start()
    addPane({ machine: 'm1', path: '/r' })
    addPane({ machine: 'local', path: '/w/x' })
    addPane({ machine: 'm1', path: '/s' })
    await settle()
    const stays = ids()[1]!
    const field = listOf(stays).get('[data-test=panel-path]').element as HTMLElement
    field.focus()
    await machineEvent('machine.removed', { id: 'm1', name: 'B' })
    expect(ids()).toEqual([stays])
    expect(document.activeElement).toBe(field)
  })

  it('kept on a machine: closed only once the machines are known not to have it', async () => {
    sessionStorage.setItem(PANES_KEY, kept({ ...loc('/r', [], 'm1'), width: 280 }))
    const machines = later()
    signedInWith()
    answer('GET /api/machines', machines.reply)
    await open('/sessions/S1')
    openRightPanel()
    await settle()
    expect(ids()).toHaveLength(1)
    machines.give({ status: 200, body: { machines: [], configHosts: [] } })
    await settle()
    expect(ids()).toEqual([])
  })

  it('the machine offline: what was read stays, greyed, and the others go on', async () => {
    give(LIST('/r', 0, 'm1'), page('/r', [file('r.txt')]))
    await start()
    const id = addPane({ machine: 'm1', path: '/r' })
    await settle()
    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    expect(listOf(id).get('[data-test=tree-name]').text()).toBe('r.txt')
    expect(treeOf(id).dataset.stale).toBe('true')
    expect(listOf(id).find('[data-test=panel-offline]').exists()).toBe(true)
    expect(treeOf('main').dataset.stale).toBeUndefined()
    expect(listOf('main').find('[data-test=panel-offline]').exists()).toBe(false)
  })

  it('the folder gone: the list stays and says why', async () => {
    give(LIST('/w/gone'), error(404, 'DIR_NOT_FOUND', 'No such folder.'))
    await start()
    const id = addPane({ machine: 'local', path: '/w/gone' })
    await settle()
    expect(ids()).toEqual([id])
    expect(listOf(id).get('[data-test=panel-error]').text()).toContain('No such folder.')
    expect(listOf('main').find('[data-test=panel-error]').exists()).toBe(false)
  })

  it('the folder renamed in the Hub: the list, and what is kept, go along', async () => {
    await start()
    addPane({ machine: 'local', path: '/w/old/in' })
    await settle()
    await retargetPath('local', '/w/old', '/w/new')
    await settle()
    expect(extra(0).location).toEqual(loc('/w/new/in'))
    expect(both()[0]).toBe(kept({ ...loc('/w/new/in'), width: 280 }))
    expect(folderOf('local', '/w/new/in')?.status).toBe('ready')
  })
})

describe('how far a list is scrolled (V14)', () => {
  it('is the same after the panel was closed', async () => {
    give(LIST('/w/x'), page('/w/x', MANY))
    await start()
    const id = addPane({ machine: 'local', path: '/w/x' })
    await settle()
    await scrollTree(id, 840)
    closeRightPanel()
    await settle()
    expect(byTest('tree').exists()).toBe(false)
    openRightPanel()
    await settle()
    expect(treeOf(id).scrollTop).toBe(840)
  })

  it('and after locking, once as many items as before are read again', async () => {
    const PAGE = 2000
    const part = (offset: number) => {
      const names = Array.from({ length: PAGE }, (_, i) => file(`b${offset + i}`))
      const p = page('/w/x/big', names, { parent: '/w/x' })
      return { ...p, body: { ...p.body, total: 5000, offset } }
    }
    give(LIST('/w/x'), page('/w/x', [dir('big'), ...MANY]))
    for (const at of [0, PAGE]) give(LIST('/w/x/big', at), part(at))
    give(LIST('/w/x/big', 2 * PAGE), 'pending')
    await start()
    const id = addPane({ machine: 'local', path: '/w/x' })
    toggleExpanded(extra(0), '/w/x/big')
    await settle()
    await scrollTree(id, PAGE * 28 - 700)
    expect(folderOf('local', '/w/x/big')).toMatchObject({ entries: { length: 2 * PAGE } })
    const top = 1000 * 28
    await scrollTree(id, top)
    calls.length = 0
    const second = later()
    give(LIST('/w/x/big', PAGE), second.reply)

    await lockAndUnlock()
    expect([0, PAGE].map((at) => listed(LIST('/w/x/big', at)))).toEqual([1, 1])
    // On the way back what the browser shows is not yet the list's place.
    treeOf(id).scrollTop = 5000
    treeOf(id).dispatchEvent(new Event('scroll'))
    expect(extra(0).scrollTop).toBe(top)
    second.give(part(PAGE))
    await settle()
    expect(treeOf(id).scrollTop).toBe(top)
    expect(listed(LIST('/w/x/big', 2 * PAGE))).toBe(0)
    await scrollTree(id, 560)
    expect(extra(0).scrollTop).toBe(560)
  })

  it("a file's tab marks the file and leaves it; a path typed scrolls its list alone", async () => {
    give(LIST('/w/x'), page('/w/x', MANY))
    kinds['/w/x/f150'] = 'file'
    await start()
    setRoot(panes.main, '/w/x')
    pinMain()
    const id = addPane({ machine: 'local', path: '/w/x' })
    const other = addPane({ machine: 'local', path: '/w/x' })
    await settle()
    const tops = () => ['main', id, other].map((i) => treeOf(i).scrollTop > 100 * 28)
    openFile('local', '/w/x/f5')
    await settle()
    const marked = (i: string) => listOf(i).findAll('[data-test=tree-row][data-revealed]').length
    expect(['main', id, other].map(marked)).toEqual([1, 1, 1])
    openFile('local', '/w/x/f150')
    await settle()
    expect(tops()).toEqual([false, false, false])

    const field = listOf(id).get('[data-test=panel-path]')
    await field.setValue('/w/x/f150')
    await field.trigger('keydown', { key: 'Enter' })
    await settle()
    expect(activeTab.value).toMatchObject({ kind: 'file', path: '/w/x/f150' })
    expect(tops()).toEqual([false, true, false])
  })
})

describe('a folder link (V15, V16, V17)', () => {
  const lit = () => wrapper.findAll('[data-flash]').map((p) => p.attributes('data-pane'))

  it('opens a list of its own; the main one, pinned or not, and the focus stay', async () => {
    await start()
    toggleExpanded(panes.main, '/w/p/a')
    await settle()
    const focused = byTest('files-button').element as HTMLElement
    focused.focus()
    for (const pin of [unpinMain, pinMain]) {
      pin()
      // Also the folder the main list is at.
      openFolderLink('local', pin === pinMain ? '/w/p' : '/w/docs')
      await settle()
      expect(panes.main.location).toEqual(loc('/w/p', ['/w/p/a']))
      expect(document.activeElement).toBe(focused)
    }
    expect(panes.extra.map((p) => p.location)).toEqual([loc('/w/docs'), loc('/w/p')])
    expect(lit()).toEqual([])
    expect(recorded()).toBe(0)
  })

  it('already open in a list added: that one lights for a second, and shows the folder', async () => {
    answer('GET /api/files/trash', { status: 200, body: { items: [] } })
    await start()
    openFolderLink('local', '/w/docs')
    openFolderLink('m1', '/w/docs')
    await settle()
    const [here, there] = ids() as [string, string]
    expect(extra(1).location).toEqual(loc('/w/docs', [], 'm1'))
    await press(here, 'panel-places')
    await press(here, 'place-trash')
    expect(trashOpen(here)).toBe(true)
    vi.useFakeTimers()
    try {
      openFolderLink('local', '/w/docs/')
      await settle()
      expect(lit()).toEqual([here])
      expect(trashOpen(here)).toBe(false)
      vi.advanceTimersByTime(700)
      // Asked for again: a whole second from here.
      openFolderLink('local', '/w/docs')
      vi.advanceTimersByTime(700)
      await settle()
      expect(lit()).toEqual([here])
      vi.advanceTimersByTime(300)
      await settle()
      expect(lit()).toEqual([])
    } finally {
      vi.useRealTimers()
    }
    expect(ids()).toEqual([here, there])
  })

  it('opens the panel, the sidebar staying where 220 is left; closes the transfers', async () => {
    setWidth(1000)
    signedInWith()
    await open('/sessions/S1')
    expect(cols()).toBe('280px minmax(0,1fr)')
    openFolderLink('local', '/w/docs')
    await settle()
    expect(rightPanel.open).toBe(true)
    expect(cols()).toBe('280px minmax(0,1fr) 240px')

    for (const path of ['/w/docs', '/w/more']) {
      transfersView.open = true
      openFolderLink('local', path)
      expect(transfersView.open).toBe(false)
    }
    expect(ids()).toHaveLength(2)
  })
})
