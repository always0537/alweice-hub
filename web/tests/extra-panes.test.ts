// The file lists beside the main one (PRD-43 I7): added, closed, each with its own place and width.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { clipboard, setClipboard } from '../src/files/clipboard'
import { addPane, closePane, paneWidth } from '../src/files/extraPanes'
import type { PanelLocation } from '../src/files/panel'
import { panes, setMachine, setRoot, toggleExpanded } from '../src/files/panes'
import { folderOf, resetTree } from '../src/files/tree'
import { clearSelection, selection } from '../src/files/treeActions'
import {
  closeRightPanel,
  openRightPanel,
  resetRightPanel,
  rightPanel,
} from '../src/workspace/layout'
import { give, useAnyCore } from './any-core'
import {
  answer,
  calls,
  later,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { byTest, dir, file, hello, LIST, listed, listOf, m1, page } from './tree-helpers'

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
})
