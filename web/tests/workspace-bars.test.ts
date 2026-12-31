import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Session } from '../src/api'
import AgentLogo from '../src/components/ui/AgentLogo.vue'
import Icon from '../src/components/ui/Icon.vue'
import { iconPaths } from '../src/components/ui/icons'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { resetRightPanel } from '../src/workspace/layout'
import { activeTab, openFile, TABS_KEY, tabKey, tabs, type Tab } from '../src/workspace/tabs'
import { setDrawer, ui } from '../src/ui'
import { viewOf } from './edit-view-helpers'
import { serveEdit } from './file-tab-helpers'
import {
  answer,
  aTerminal,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  setScreenWidth,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

vi.mock('../src/terminal/xterm', async () => await import('./fake-xterm'))

useFakeCore()

const setWidth = (value: number) =>
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })

beforeEach(() => resetRightPanel())
afterEach(() => setWidth(1024))

const agent = {
  id: 'A1',
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
}
const box: MachineView = {
  id: 'a',
  name: 'box',
  target: 'wc@box',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
}

function signedInWith(sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
}

function servedFile(path: string, text = 'x') {
  const raw = new TextEncoder().encode(text)
  const size = String(raw.length)
  answer(`GET /api/files/content?path=${encodeURIComponent(path)}&offset=0`, {
    status: 200,
    headers: { 'X-File-Size': size, 'X-File-Mtime': '1', 'X-File-Kind': 'text', 'X-File-Encoding': 'utf-8' },
    raw,
  })
  answer('POST /api/files/watch', { status: 200, body: { lease: 'L1', watching: [path], fallback: [] } })
  answer('POST /api/files/stat', {
    status: 200,
    body: { items: [{ path, kind: 'file', size: raw.length, mtime: 1 }] },
  })
  serveEdit(path, text)
}

function answerFilePanel() {
  answer('GET /api/files/list?path=~&offset=0', {
    status: 200,
    body: { path: '/h', parent: '/', roots: ['/'], total: 0, offset: 0, entries: [], mtime: 1 },
  })
  answer('POST /api/files/watch', {
    status: 200,
    body: { lease: 'L1', watching: ['/h'], fallback: [] },
  })
  answer('POST /api/files/stat', { status: 200, body: { items: [{ path: '/h', kind: 'dir', mtime: 1 }] } })
}

const session = (id: string, machine = 'local'): Tab => ({ kind: 'session', machine, id })
const file = (path: string, machine = 'local'): Tab => ({ kind: 'file', machine, path })

const kept = (list: Tab[]) =>
  sessionStorage.setItem(TABS_KEY, JSON.stringify({ tabs: list, active: null }))

const bar = () => wrapper.get('[data-test=tab-bar]')
const tabButtons = () => bar().findAll('[data-test=tab]')
const tabOf = (t: Tab) => {
  const found = tabButtons().find((b) => b.attributes('data-key') === tabKey(t))
  if (!found) throw new Error(`no tab ${tabKey(t)}`)
  return found
}
const ids = () => tabs.value.map((t) => ('path' in t ? t.path : t.id))
const path = () => router.currentRoute.value.path
const titleOf = (t: Tab) => tabOf(t).get('[data-test=tab-title]').text()
const detailOf = (t: Tab) => {
  const d = tabOf(t).find('[data-test=tab-detail]')
  return d.exists() ? d.text() : null
}

describe('the tab bar', () => {
  it("names each tab, with what tells files of one name apart", async () => {
    kept([
      session('S1'),
      file('/w/docs/README.md'),
      file('/w/src/README.md'),
      file('/w/notes.md'),
      file('/srv/run.log', 'a'),
    ])
    const list = later()
    signedInWith([sessionOf('S1')])
    answer('GET /api/sessions', list.reply)
    answer('GET /api/machines', { status: 200, body: { machines: [box], configHosts: [] } })
    answer('GET /api/machines/a/api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'Ra' } })
    answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
    await open('/')
    expect(titleOf(session('S1'))).toBe('Loading…')
    list.give({ status: 200, body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' } })
    await settle()
    expect(titleOf(session('S1'))).toBe('Title S1')
    expect(tabOf(session('S1')).findComponent(AgentLogo).props('kind')).toBe('claude')
    expect(detailOf(session('S1'))).toBeNull()

    expect(titleOf(file('/w/docs/README.md'))).toBe('README.md')
    expect(detailOf(file('/w/docs/README.md'))).toBe('· docs')
    expect(detailOf(file('/w/src/README.md'))).toBe('· src')
    expect(titleOf(file('/w/notes.md'))).toBe('notes.md')
    expect(detailOf(file('/w/notes.md'))).toBeNull()
    expect(tabOf(file('/w/notes.md')).findComponent(AgentLogo).exists()).toBe(false)
    expect(tabOf(file('/w/notes.md')).find('svg').exists()).toBe(true)
    expect(tabOf(file('/w/notes.md')).attributes('data-tip')).toBe('/w/notes.md')
    expect(titleOf(file('/srv/run.log', 'a'))).toBe('run.log')
    expect(detailOf(file('/srv/run.log', 'a'))).toBe('· box')
  })

  it('a terminal has its icon and its name, also in the list, and follows a new name', async () => {
    const T1: Tab = { kind: 'terminal', machine: 'local', id: 'T1' }
    kept([session('S1'), T1])
    signedInWith([sessionOf('S1')])
    answer('GET /api/terminals', { status: 200, body: { terminals: [aTerminal('T1')] } })
    await open('/sessions/S1')
    expect(titleOf(T1)).toBe('Shell T1')
    expect(tabOf(T1).findComponent(Icon).props('name')).toBe('terminal')

    lastSocket().serverSend({
      seq: 9,
      type: 'terminal.updated',
      session: null,
      data: aTerminal('T1', { name: 'build' }),
    })
    await settle()
    expect(titleOf(T1)).toBe('build')
    const item = wrapper.findAll('[data-test=tab-list-item]')[1]!
    expect(item.text()).toBe('build')
    expect(item.findComponent(Icon).props('name')).toBe('terminal')

    await item.trigger('click')
    await settle()
    expect(path()).toBe('/terminals/T1')
    const narrow = wrapper.get('[data-test=narrow-bar]')
    expect(narrow.get('[data-test=narrow-title]').text()).toBe('build')
    expect(narrow.html()).toContain(iconPaths.terminal.slice(0, 20))
  })

  it('a tab goes to its tab, its × closes it, and dragging moves it', async () => {
    kept([session('S1'), session('S2'), session('S3')])
    signedInWith([sessionOf('S1'), sessionOf('S2'), sessionOf('S3')])
    await open('/sessions/S1')
    expect(tabButtons()).toHaveLength(3)
    expect(tabOf(session('S1')).attributes('aria-current')).toBe('page')
    expect(tabOf(session('S1')).attributes('draggable')).toBe('true')

    await tabOf(session('S2')).trigger('click')
    await settle()
    expect(path()).toBe('/sessions/S2')
    expect(tabOf(session('S2')).attributes('aria-current')).toBe('page')
    expect(tabOf(session('S1')).attributes('aria-current')).toBeUndefined()

    await tabOf(session('S1')).trigger('dragstart')
    await tabOf(session('S3')).element.parentElement!.dispatchEvent(new Event('drop'))
    await settle()
    expect(ids()).toEqual(['S2', 'S3', 'S1'])
    expect(tabButtons().map((b) => b.attributes('data-key'))).toEqual(
      [session('S2'), session('S3'), session('S1')].map(tabKey),
    )

    const close = tabOf(session('S2')).element.parentElement!.querySelector(
      '[data-test=tab-close]',
    ) as HTMLElement
    expect(close.getAttribute('aria-label')).toBe('Close')
    close.click()
    await settle()
    expect(ids()).toEqual(['S3', 'S1'])
    expect(path()).toBe('/sessions/S3')
  })

  it('a middle click closes a tab; another button does not', async () => {
    kept([session('S1'), session('S2'), session('S3')])
    signedInWith([sessionOf('S1'), sessionOf('S2'), sessionOf('S3')])
    await open('/sessions/S2')

    await tabOf(session('S1')).trigger('auxclick', { button: 2 })
    await settle()
    expect(ids()).toEqual(['S1', 'S2', 'S3'])

    await tabOf(session('S2')).trigger('auxclick', { button: 1 })
    await settle()
    expect(ids()).toEqual(['S1', 'S3'])
    expect(path()).toBe('/sessions/S3')
  })

  it('All tabs lists every tab, goes to one, and closes one', async () => {
    kept([session('S1'), session('S2'), file('/w/a.md')])
    signedInWith([sessionOf('S1'), sessionOf('S2')])
    await open('/sessions/S1')
    const more = wrapper.get('[data-test=all-tabs]')
    expect(more.attributes('aria-label')).toBe('All tabs')
    expect(more.attributes('data-tip')).toBe('All tabs')
    await more.trigger('click')
    await settle()
    const rows = () => wrapper.get('[data-test=tab-list]').findAll('[data-test=tab-list-item]')
    expect(rows().map((r) => r.text())).toEqual(['Title S1', 'Title S2', 'a.md'])
    expect(rows()[0]!.attributes('aria-current')).toBe('page')
    expect(rows()[0]!.attributes('draggable')).toBeUndefined()

    await rows()[1]!.trigger('click')
    await settle()
    expect(path()).toBe('/sessions/S2')

    await more.trigger('click')
    const closes = wrapper.get('[data-test=tab-list]').findAll('[data-test=tab-list-close]')
    expect(closes[0]!.attributes('aria-label')).toBe('Close')
    await closes[0]!.trigger('click')
    await settle()
    expect(ids()).toEqual(['S2', '/w/a.md'])
    expect(rows()).toHaveLength(2)

    await rows()[1]!.trigger('auxclick', { button: 1 })
    await settle()
    expect(ids()).toEqual(['S2'])
    expect(path()).toBe('/sessions/S2')
  })

  it('no tabs: no All tabs', async () => {
    signedInWith([])
    await open('/')
    expect(tabButtons()).toHaveLength(0)
    expect(wrapper.find('[data-test=all-tabs]').exists()).toBe(false)
    expect(wrapper.find('[data-test=tab-close]').exists()).toBe(false)
  })

  it('the tabs are outside the content', async () => {
    kept([session('S1')])
    signedInWith([sessionOf('S1')])
    await open('/sessions/S1')
    expect(wrapper.get('[data-test=content]').find('[data-test=tab-bar]').exists()).toBe(false)
    expect(wrapper.get('[data-test=content]').attributes()).toHaveProperty('data-part-content')
  })
})

describe('the files panel on a wide screen', () => {
  const grid = () => wrapper.get('[data-test=sidebar]').element.parentElement as HTMLElement
  const cols = () => grid().style.getPropertyValue('--rail-cols')
  const panel = () => wrapper.find('[data-test=right-panel]')
  const files = () => wrapper.get('[data-test=files-button]')

  it('Files opens and closes it, and its width is dragged, kept and restored', async () => {
    setWidth(1600)
    signedInWith([])
    answerFilePanel()
    await open('/')
    expect(panel().exists()).toBe(false)
    expect(cols()).toBe('280px minmax(0,1fr)')
    expect(files().attributes('aria-label')).toBe('Side panel')
    expect(files().attributes('data-tip')).toBe('Side panel')
    expect(files().attributes('aria-pressed')).toBe('false')

    await files().trigger('click')
    expect(files().attributes('aria-pressed')).toBe('true')
    expect(panel().attributes('aria-label')).toBe('Side panel')
    expect(panel().find('[data-test=file-panel]').exists()).toBe(true)
    expect(cols()).toBe('280px minmax(0,1fr) 280px')

    await wrapper.get('[data-test=hide-sidebar]').trigger('click')
    expect(cols()).toBe('minmax(0,1fr) 280px')
    await wrapper.get('[data-test=show-sidebar]').trigger('click')

    const handle = wrapper.get('[data-test=right-resize]')
    expect(handle.attributes('role')).toBe('separator')
    expect(handle.attributes('aria-valuemin')).toBe('220')
    expect(handle.attributes('aria-valuemax')).toBe('480')
    const now = () => handle.attributes('aria-valuenow')
    const key = (k: string) => handle.trigger('keydown', { key: k })
    expect(now()).toBe('280')
    await key('ArrowLeft')
    expect(now()).toBe('296')
    expect(cols()).toBe('280px minmax(0,1fr) 296px')
    await key('ArrowRight')
    await key('ArrowRight')
    expect(now()).toBe('264')
    await key('Home')
    expect(now()).toBe('220')
    await key('End')
    expect(now()).toBe('480')
    await handle.trigger('dblclick')
    expect(now()).toBe('280')
    await key('ArrowLeft')

    wrapper.unmount()
    resetSession()
    resetSessions()
    resetRightPanel()
    signedInWith([])
    await open('/')
    expect(panel().exists()).toBe(true)
    expect(wrapper.get('[data-test=right-resize]').attributes('aria-valuenow')).toBe('296')

    await files().trigger('click')
    expect(files().attributes('aria-pressed')).toBe('false')
    expect(panel().exists()).toBe(false)
    expect(cols()).toBe('280px minmax(0,1fr)')
  })

  it('opening it closes the sidebar only when the main area would be too narrow', async () => {
    signedInWith([])
    answerFilePanel()
    await open('/')
    await files().trigger('click')
    await settle()
    expect(wrapper.find('[data-test=show-sidebar]').exists()).toBe(true)
    expect(panel().exists()).toBe(true)

    await files().trigger('click')
    await wrapper.get('[data-test=show-sidebar]').trigger('click')
    setWidth(1280)
    await files().trigger('click')
    await settle()
    expect(wrapper.find('[data-test=show-sidebar]').exists()).toBe(false)
    expect(panel().exists()).toBe(true)

    setWidth(1000)
    window.dispatchEvent(new Event('resize'))
    await settle()
    expect(panel().exists()).toBe(false)
    expect(wrapper.find('[data-test=show-sidebar]').exists()).toBe(false)
    setWidth(1280)
    window.dispatchEvent(new Event('resize'))
    await settle()
    expect(panel().exists()).toBe(false)
  })
})

describe('a file tab', () => {
  it('shows the file in place of the conversation', async () => {
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path: '/w/b.txt' } })
    servedFile('/w/b.txt')
    signedInWith([])
    await open('/files/zz')
    expect(activeTab.value).toEqual(file('/w/b.txt'))
    expect(wrapper.find('[data-test=content] [data-test=file-tab]').exists()).toBe(true)
    expect(viewOf(wrapper).state.doc.toString()).toBe('x')
    expect(tabOf(file('/w/b.txt')).attributes('aria-current')).toBe('page')
  })
})

describe('the narrow-screen bar', () => {
  const narrow = () => wrapper.get('[data-test=narrow-bar]')

  it('is the only one, also on a conversation', async () => {
    kept([session('S1')])
    signedInWith([sessionOf('S1')])
    await open('/sessions/S1')
    expect(wrapper.findAll('[data-test=narrow-bar]')).toHaveLength(1)
    expect(narrow().isVisible()).toBe(false)
    expect(bar().isVisible()).toBe(true)
    setWidth(375)
    window.dispatchEvent(new Event('resize'))
    await settle()
    expect(narrow().isVisible()).toBe(true)
    expect(wrapper.find('[data-test=tab-bar]').exists()).toBe(false)
    setWidth(1024)
    window.dispatchEvent(new Event('resize'))
    await settle()
    expect(wrapper.findAll('[data-test=open-list]')).toHaveLength(1)
    expect(narrow().get('[data-test=narrow-title]').text()).toBe('Title S1')
    expect(narrow().find('[data-test=narrow-rename]').exists()).toBe(true)
    expect(narrow().find('[role=img]').exists()).toBe(true)
    expect(wrapper.get('[data-test=content]').find('[data-test=narrow-bar]').exists()).toBe(false)
  })

  it("a file's tab: its name, nothing to rename and no status", async () => {
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path: '/w/b.txt' } })
    servedFile('/w/b.txt')
    signedInWith([])
    await open('/files/zz')
    expect(narrow().get('[data-test=narrow-title]').text()).toBe('b.txt')
    expect(narrow().find('[data-test=narrow-rename]').exists()).toBe(false)
    expect(narrow().find('[role=img]').exists()).toBe(false)
  })

  it('no current tab: no title', async () => {
    kept([session('S1')])
    signedInWith([sessionOf('S1')])
    await open('/')
    expect(narrow().find('[data-test=narrow-title]').exists()).toBe(false)
  })

  it('the number of tabs lists them, to go to one or close one', async () => {
    kept([session('S1'), session('S2'), file('/w/a.md')])
    signedInWith([sessionOf('S1'), sessionOf('S2')])
    await open('/sessions/S1')
    const count = narrow().get('[data-test=tab-count]')
    expect(count.text()).toBe('3')
    expect(count.attributes('aria-label')).toBe('3 tabs')
    await count.trigger('click')
    await settle()
    const list = () => narrow().get('[data-test=tab-list]')
    const rows = () => list().findAll('[data-test=tab-list-item]')
    expect(rows().map((r) => r.text())).toEqual(['Title S1', 'Title S2', 'a.md'])
    expect(rows().every((r) => r.attributes('draggable') === undefined)).toBe(true)
    await rows()[1]!.trigger('click')
    await settle()
    expect(path()).toBe('/sessions/S2')
    await count.trigger('click')
    await list().findAll('[data-test=tab-list-close]')[0]!.trigger('click')
    await settle()
    expect(ids()).toEqual(['S2', '/w/a.md'])
    expect(narrow().get('[data-test=tab-count]').text()).toBe('2')
  })

  it('no tabs: no number', async () => {
    signedInWith([])
    await open('/')
    expect(narrow().find('[data-test=tab-count]').exists()).toBe(false)
  })
})

describe('the files panel on a narrow screen', () => {
  beforeEach(() => {
    setScreenWidth(375)
    setWidth(375)
  })
  const panel = () => wrapper.find('[data-test=right-panel]')

  it('Files opens its drawer, Close closes it, and the two drawers never open together', async () => {
    signedInWith([])
    await open('/')
    expect(panel().exists()).toBe(false)
    setDrawer(true)
    const files = wrapper.get('[data-test=narrow-files]')
    expect(files.attributes('aria-label')).toBe('Side panel')
    await files.trigger('click')
    expect(ui.rightDrawer).toBe(true)
    expect(ui.drawer).toBe(false)
    expect(panel().classes()).not.toContain('max-md:invisible')
    const close = wrapper.get('[data-test=right-close]')
    expect(close.attributes('aria-label')).toBe('Close')
    await close.trigger('click')
    expect(ui.rightDrawer).toBe(false)
    expect(panel().exists()).toBe(false)
  })

  it('opening a file from it closes it and puts the focus on the content', async () => {
    servedFile('/w/a.md')
    answer(
      'POST /api/files/link',
      { status: 200, body: { code: 'c1' } },
      { status: 200, body: { code: 'c2' } },
    )
    signedInWith([])
    await open('/')
    await wrapper.get('[data-test=narrow-files]').trigger('click')
    openFile('local', '/w/a.md')
    await settle()
    expect(ui.rightDrawer).toBe(false)
    expect(path()).toBe('/files/c1')
    expect(document.activeElement?.hasAttribute('data-part-content')).toBe(true)

    ;(document.activeElement as HTMLElement).blur()
    await wrapper.get('[data-test=narrow-files]').trigger('click')
    openFile('local', '/w/a.md')
    await settle()
    expect(ui.rightDrawer).toBe(false)
    expect(document.activeElement?.hasAttribute('data-part-content')).toBe(true)
  })

  it('the address changing closes it', async () => {
    kept([session('S1')])
    signedInWith([sessionOf('S1')])
    await open('/')
    await wrapper.get('[data-test=narrow-files]').trigger('click')
    await router.push('/sessions/S1')
    await settle()
    expect(ui.rightDrawer).toBe(false)
  })
})

describe('the buttons of the side panel', () => {
  it('have an icon of their own, not the one of Files', async () => {
    setWidth(1600)
    signedInWith([])
    answerFilePanel()
    await open('/')
    const iconOf = (selector: string) => wrapper.get(selector).getComponent(Icon).props('name')
    for (const test of ['files-button', 'narrow-files']) {
      expect(iconOf(`[data-test=${test}]`)).toBe('rightPanel')
      expect(wrapper.get(`[data-test=${test}]`).attributes('aria-label')).toBe('Side panel')
    }
    await wrapper.get('[data-test=files-button]').trigger('click')
    expect(iconOf('[data-test=right-view][data-view=files]')).toBe('files')
  })
})
