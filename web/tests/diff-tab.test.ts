import { mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import DiffView from '../src/components/conversation/DiffView.vue'
import { sessionPath } from '../src/paths'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { setRightDrawer, ui } from '../src/ui'
import { resetRightPanel } from '../src/workspace/layout'
import {
  activeTab,
  currentPart,
  type DiffGroup,
  insertTab,
  moveTab,
  openDiff,
  openSession,
  parts,
  retargetFiles,
  showTab,
  type Tab,
  tabKey,
  tabs,
} from '../src/workspace/tabs'
import { fakeBrowser } from './edit-windows-helpers'
import { box } from './file-tab-helpers'
import {
  answer,
  calls,
  error,
  lastSocket,
  load,
  open,
  router,
  sessionOf,
  settle,
  signOut,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import {
  arrive,
  conversation,
  fakeWindows,
  file,
  forgetWindows,
  openWindow,
  type Win,
} from './windows-helpers'

useFakeCore()

type DiffTab = Tab & { kind: 'diff' }

const ROOT = '/w/app'
const PATH = 'src/login.ts'
const FULL = '/w/app/src/login.ts'
const diff = (over: Partial<DiffTab> = {}): DiffTab => ({
  kind: 'diff',
  machine: 'local',
  root: ROOT,
  path: PATH,
  from: null,
  group: 'uncommitted',
  ...over,
})
const S = conversation

const LINK = 'POST /api/files/link'
const links = () =>
  calls.filter((c) => `${c.method} ${c.path}` === LINK).map((c) => JSON.parse(c.body!) as unknown)
const address = () => router.currentRoute.value.fullPath

function served(machine: Partial<MachineView> = {}) {
  const sessions = [sessionOf('S1'), sessionOf('S2')]
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  const machines = [box({ features: ['files', 'git-changes'], ...machine })]
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  answer('GET /api/machines/m1/api/sessions', { status: 200, body: { sessions: [], seq: 0, run: 'A' } })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  answer(LINK, ...['c1', 'c2', 'c3', 'c4'].map((code) => ({ status: 200, body: { code } })))
}

async function started() {
  served()
  await open('/')
  for (const id of ['S1', 'S2']) {
    openSession('local', id)
    await settle()
  }
  showTab(tabKey(S('S1')))
  await settle()
}

async function picked({ machine, root, path, from, group }: DiffTab = diff()) {
  openDiff(machine, root, { path, from }, group)
  await settle()
}

const titled = (place: string) =>
  wrapper.findAll(`[data-test=${place}]`).find((t) => t.text() === 'login.ts')!

const removeMachine = async () => {
  const data = { id: 'm1' }
  lastSocket().serverSend({ machine: 'local', seq: 1, type: 'machine.removed', session: null, data })
  await settle()
}

beforeEach(() => resetRightPanel())

describe('the rows of a diff', () => {
  it('a gap between the pieces', () => {
    const line = '@@ -8,6 +8,7 @@ function login()'
    const w = mount(DiffView, { props: { rows: [{ kind: 'gap', line }, { kind: 'add', line: 'x' }] } })
    const [gap, added] = w.findAll('[data-row]')
    expect(gap!.attributes('data-row')).toBe('gap')
    expect(gap!.text()).toBe(line)
    expect(gap!.classes()).toContain('text-faint')
    expect(gap!.classes()).not.toContain('bg-add')
    expect(added!.text()).toBe('+x')
    w.unmount()
  })
})

describe('the tab', () => {
  it('opening a diff', async () => {
    await started()
    await picked()
    expect(tabs.value).toEqual([S('S1'), diff(), S('S2')])
    expect(activeTab.value).toEqual(diff())

    showTab(tabKey(S('S2')))
    await settle()
    await picked()
    expect(tabs.value).toHaveLength(3)
    expect(activeTab.value).toEqual(diff())

    await picked(diff({ group: 'committed' }))
    expect(tabs.value).toEqual([S('S1'), diff(), diff({ group: 'committed' }), S('S2')])

    insertTab(file(FULL), null)
    await settle()
    await picked()
    expect(tabs.value).toContainEqual(file(FULL))
    expect(activeTab.value).toEqual(diff())
    expect(tabs.value).toHaveLength(5)
  })

  it('opening the diff of a file renamed since', async () => {
    await started()
    await picked()
    const renamed = diff({ from: 'src/sign-in.ts' })
    await picked(renamed)
    expect(tabs.value).toEqual([S('S1'), renamed, S('S2')])
    expect(links().at(-1)).toMatchObject({ diff: { from: 'src/sign-in.ts' } })
    expect(address()).toBe('/files/c2')
  })

  it('closes the drawer', async () => {
    vi.stubGlobal('innerWidth', 400)
    await started()
    setRightDrawer(true)
    await settle()
    await picked()
    expect(ui.rightDrawer).toBe(false)
    const body = wrapper.get('[data-test=content] [data-test=diff-body]').element
    expect(document.activeElement).toBe(body)
  })

  it('its address', async () => {
    await started()
    await picked()
    const link = { path: PATH, diff: { root: ROOT, group: 'uncommitted', from: null } }
    expect(links()).toEqual([{ machine: 'local', ...link }])
    expect(address()).toBe('/files/c1')
    await picked(diff({ machine: 'm1' }))
    expect(links()[1]).toEqual({ machine: 'm1', ...link })
    expect(address()).toBe('/m/m1/files/c2')
  })

  it.each<[string, DiffTab, string]>([
    ['here', diff({ from: 'src/old.ts', group: 'committed' }), '/files/k1'],
    ['on another machine', diff({ machine: 'm1' }), '/m/m1/files/k1'],
  ])('loading its address, %s', async (_, tab, at) => {
    served()
    const { machine, path, root, group, from } = tab
    const link = { machine, path, diff: { root, group, from } }
    answer('POST /api/files/link/resolve', { status: 200, body: link })
    await load(at)
    expect(tabs.value).toEqual([tab])
    expect(activeTab.value).toEqual(tab)
    expect(wrapper.find('[data-test=diff-tab]').exists()).toBe(true)
    expect(address()).toBe(at)
  })

  it('loading its address, its code gone', async () => {
    served()
    answer('POST /api/files/link/resolve', error(404, 'LINK_GONE', 'This link no longer works.'))
    await load('/files/k1')
    expect(tabs.value).toEqual([])
    expect(wrapper.get('[data-test=link-gone]').text()).toBe('This link no longer works.')
  })

  it('when it goes: the machine removed, a file renamed in the Hub', async () => {
    await started()
    lastSocket().serverOpen()
    const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }
    lastSocket().serverSend(hello)
    await picked()
    await picked(diff({ machine: 'm1' }))
    await removeMachine()
    expect(tabs.value).toEqual([S('S1'), diff(), S('S2')])

    await retargetFiles('local', FULL, '/w/app/src/sign-in.ts')
    await retargetFiles('local', ROOT, '/w/other')
    expect(tabs.value).toEqual([S('S1'), diff(), S('S2')])
  })

  it('when it goes: signed out', async () => {
    answer('POST /api/auth/logout', { status: 204 })
    await started()
    await picked()
    await signOut()
    expect(tabs.value).toEqual([])
    resetSession()
    resetSessions()
  })

  it.each<[DiffGroup, string]>([
    ['uncommitted', 'Not committed'],
    ['committed', 'Committed'],
  ])('its title: %s', async (group, name) => {
    await started()
    const tab = diff({ group })
    await picked(tab)
    for (const place of [titled('tab'), titled('tab-list-item')]) {
      expect(place.text()).toBe('login.ts')
      expect(place.attributes('data-tip')).toBe(FULL)
      expect(place.get('[role=img]').attributes('aria-label')).toBe(name)
    }
    const narrow = wrapper.get('[data-test=narrow-bar]')
    expect(narrow.get('[data-test=narrow-title]').text()).toBe('login.ts')
    expect(narrow.get('[data-test=narrow-title]').attributes('data-tip')).toBe(FULL)
    expect(narrow.get('[data-test=group-icon]').attributes('aria-label')).toBe(name)
  })

  it('its title: picked in the bar and in the list, it is the current one', async () => {
    await started()
    await picked()
    for (const place of ['tab', 'tab-list-item']) {
      showTab(tabKey(S('S1')))
      await settle()
      await titled(place).trigger('click')
      await settle()
      expect(activeTab.value).toEqual(diff())
    }
    expect(tabs.value).toHaveLength(3)
    showTab(tabKey(S('S1')))
    await settle()
    expect(address()).toBe(sessionPath('local', 'S1'))
  })

  it('split and moved, in one window', async () => {
    await started()
    await picked()
    const first = currentPart.value
    moveTab(tabKey(diff()), { part: first, side: 'right' })
    await settle()
    expect(parts.value.map((p) => p.tabs)).toEqual([[S('S1'), S('S2')], [diff()]])
    expect(wrapper.findAll('[data-test=diff-tab]')).toHaveLength(1)
    expect(address()).toBe('/files/c1')
    moveTab(tabKey(diff()), { part: first, index: 0 })
    await settle()
    expect(parts.value.map((p) => p.tabs)).toEqual([[diff(), S('S1'), S('S2')]])
  })
})

describe('split and moved, between windows', () => {
  const GROUP = 'a'.repeat(32)
  const OTHER = 'b'.repeat(32)
  const tab = diff({ from: 'src/old.ts', group: 'committed' })

  beforeEach(() => {
    fakeBrowser()
    fakeWindows()
    answer('GET /api/auth/state', state(true, true))
    answer(LINK, { status: 200, body: { code: 'c1' } })
  })
  afterEach(() => {
    forgetWindows()
    vi.restoreAllMocks()
  })

  const settled = async () => {
    for (let i = 0; i < 3; i++) await arrive()
  }
  const inWindow = (id: string, list: Tab[], opener: Win['ref'] | null = null) =>
    openWindow({
      name: `alweice.${GROUP}.${id}`,
      moves: true,
      finds: true,
      opener,
      setup: (t) => list.forEach((x) => t.insertTab(x, null)),
    })

  it('to another window and back', async () => {
    const main = await inWindow('main', [S('S1'), tab])
    const other = await inWindow(OTHER, [S('S2')], main.ref)
    await other.go(() => void other.askFor({ from: 'main', key: tabKey(tab) }))
    await settled()
    expect(main.tabs.value).toEqual([S('S1')])
    expect(other.tabs.value).toEqual([S('S2'), tab])
    await other.go(() => void other.moveToMain(tabKey(tab)))
    await settled()
    expect(main.tabs.value).toEqual([S('S1'), tab])
    expect(other.tabs.value).toEqual([S('S2')])
  })

  it('open in another window: goes there', async () => {
    const main = await inWindow('main', [S('S1')])
    const other = await inWindow(OTHER, [tab, S('S2')], main.ref)
    await main.go(() => main.openDiff('local', ROOT, { path: PATH, from: tab.from }, tab.group))
    await settled()
    expect(main.tabs.value).toEqual([S('S1')])
    expect(vi.mocked(other.ref.focus!)).toHaveBeenCalledOnce()
    expect(other.activeTab.value).toEqual(tab)
    expect(other.tabs.value).toHaveLength(2)
  })
})
