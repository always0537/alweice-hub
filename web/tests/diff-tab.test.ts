import { mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import DiffView from '../src/components/conversation/DiffView.vue'
import type { Diff } from '../src/git'
import { machinesState } from '../src/machines'
import { sessionPath } from '../src/paths'
import { resetSession, session } from '../src/session'
import { resetSessions } from '../src/sessions'
import { setRightDrawer, ui } from '../src/ui'
import { resetRightPanel } from '../src/workspace/layout'
import {
  activeTab,
  closeTab,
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
  later,
  load,
  open,
  type Reply,
  router,
  sessionOf,
  settle,
  signOut,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { serveItems } from './split-helpers'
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
  for (const s of sessions) serveItems(s.id, [])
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

  it('open in another window that cannot come to the front, its file renamed since', async () => {
    const main = await inWindow('main', [S('S1')])
    const other = await inWindow(OTHER, [tab, S('S2')])
    const renamed = { path: PATH, from: 'src/older.ts' }
    vi.stubGlobal('open', () => null)
    await main.go(() => main.openDiff('local', ROOT, renamed, tab.group))
    await settled()
    expect(other.tabs.value).toEqual([S('S2')])
    expect(main.tabs.value).toEqual([S('S1'), { ...tab, from: 'src/older.ts' }])
  })
})

const base = (m: string) => (m === 'local' ? '' : `/api/machines/${m}`)
const askFor = ({ machine, root, path, from, group }: DiffTab = diff()) => {
  const [r, p, f] = [root, path, from ?? ''].map(encodeURIComponent)
  return `GET ${base(machine)}/api/git/diff?root=${r}&group=${group}&path=${p}&from=${f}`
}
const reads = () => calls.map((c) => `${c.method} ${c.path}`).filter((c) => c.includes('/api/git/diff?'))
const changed = (over: Partial<Diff> = {}): Diff => ({
  rows: [
    { kind: 'gap', text: '@@ -8,3 +8,3 @@ function login()' },
    { kind: 'ctx', text: '  open()', old: 8, new: 8 },
    { kind: 'del', text: '  timeout = 10', old: 9, new: null },
    { kind: 'add', text: '  timeout = <b>30</b>', old: null, new: 9 },
  ],
  shown: 'text',
  status: 'modified',
  ...over,
})
const without = (shown: Diff['shown'], status: Diff['status'] = 'modified') =>
  changed({ rows: [], shown, status })
const given = (body: Diff) => ({ status: 200, body })

const body = () => wrapper.get('[data-test=diff-body]')
const rowsShown = () => body().findAll('[data-row]').map((r) => [r.attributes('data-row'), r.text()])
const message = () => {
  const said = wrapper.find('[data-test=diff-message]')
  return said.exists() ? said.text() : null
}
const statusShown = () => {
  const said = wrapper.find('[data-test=diff-status]')
  return said.exists() ? said.text() : null
}

async function pass(ms: number) {
  await vi.advanceTimersByTimeAsync(ms)
  await settle()
}

async function showing(tab: DiffTab, ...replies: Reply[]) {
  answer(askFor(tab), ...replies)
  await picked(tab)
}

describe('its content', () => {
  beforeEach(async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] })
    await started()
  })
  afterEach(() => {
    vi.restoreAllMocks()
    wrapper.unmount()
    vi.useRealTimers()
  })

  it('the diff', async () => {
    const first = later()
    await showing(diff(), first.reply)
    expect(message()).toBe('Loading…')
    first.give(given(changed()))
    await settle()
    expect(message()).toBeNull()
    const tab = wrapper.get('[data-test=diff-tab]')
    expect(tab.get('[data-test=diff-path]').text()).toBe(FULL)
    expect(rowsShown()).toEqual([
      ['gap', '@@ -8,3 +8,3 @@ function login()'],
      ['ctx', 'open()'],
      ['del', '−  timeout = 10'],
      ['add', '+  timeout = <b>30</b>'],
    ])
    expect(tab.find('b, input, textarea, [contenteditable], button').exists()).toBe(false)
    expect(body().classes()).toContain('overflow-auto')
    expect(body().attributes('tabindex')).toBe('0')
    expect(tab.findAll('pre')).toHaveLength(1)
    expect(tab.get('pre').classes()).toEqual(expect.arrayContaining(['whitespace-pre', 'w-max']))
    expect(tab.get('pre').classes()).not.toContain('max-h-64')
  })

  it('its status', async () => {
    const renamed = diff({ from: 'src/sign-in.ts' })
    await showing(
      renamed,
      given(changed()),
      given(changed({ status: 'added' })),
      given(changed({ status: 'deleted' })),
      given(changed({ status: 'renamed' })),
      given(without('binary', 'added')),
      given(without('none', null)),
    )
    const said = [statusShown()]
    for (let i = 0; i < 5; i++) {
      await pass(3000)
      said.push(statusShown())
    }
    const names = ['Modified', 'Added', 'Deleted', 'Renamed from src/sign-in.ts', 'Added', null]
    expect(said).toEqual(names)
  })

  it('a diff on another machine', async () => {
    const there = diff({ machine: 'm1' })
    await showing(there, given(changed()))
    expect(rowsShown()).toHaveLength(4)
    await pass(3000)
    expect(reads()).toEqual([askFor(there), askFor(there)])
  })

  it.each<[Diff, DiffGroup, string]>([
    [without('binary'), 'uncommitted', "This file can't be shown."],
    [without('tooLarge'), 'uncommitted', 'This file is too large to show.'],
    [without('noLines', 'renamed'), 'committed', 'No lines changed.'],
    [without('none', null), 'uncommitted', 'No uncommitted changes in this file.'],
    [without('none', null), 'committed', 'No committed changes in this file.'],
  ])('what cannot be shown: $shown, %s', async (what, group, said) => {
    const tab = diff({ group })
    await showing(tab, given(what))
    expect(message()).toBe(said)
    expect(rowsShown()).toEqual([])
    expect(tabs.value).toContainEqual(tab)
  })

  it.each<[Reply, string]>([
    [error(404, 'FOLDER_NOT_FOLLOWED', 'x'), 'No conversation uses this folder now.'],
    [error(424, 'GIT_UNREADABLE', 'fatal: bad object'), "Can't read git: fatal: bad object"],
    [error(404, 'FOLDER_NOT_FOUND', 'x'), 'Folder not found'],
    [error(500, 'INTERNAL', 'Something broke.'), 'Something broke.'],
  ])('why there is no diff: $body.error.code', async (reply, said) => {
    await showing(diff(), given(changed()), reply)
    expect(rowsShown()).toHaveLength(4)
    await pass(3000)
    expect(message()).toBe(said)
    expect(rowsShown()).toEqual([])
    expect(statusShown()).toBeNull()
    expect(tabs.value).toContainEqual(diff())
    expect(session.phase).toBe('ready')
  })

  it.each<[string, Partial<MachineView>, string]>([
    ['offline', { state: 'offline' }, 'box is offline.'],
    ['another version', { compatible: false }, "This machine's Alweice Hub version doesn't match this one."],
    [
      'too old',
      { features: ['files'] },
      'box runs Hub 0.8.0. Update it in Machines to see its git changes.',
    ],
  ])('why there is no diff: its machine is %s', async (_, over, said) => {
    const there = diff({ machine: 'm1' })
    await showing(there, given(changed()))
    expect(rowsShown()).toHaveLength(4)
    const before = machinesState.list
    machinesState.list = [{ ...before[0]!, ...over }]
    await pass(6000)
    expect(message()).toBe(said)
    expect(rowsShown()).toEqual([])
    expect(tabs.value).toContainEqual(there)
    expect(reads()).toHaveLength(1)

    machinesState.list = before
    await settle()
    expect(reads()).toHaveLength(2)
    expect(rowsShown()).toHaveLength(4)
  })

  it('reads again while it shows', async () => {
    const slow = later()
    await showing(diff(), given(changed()), slow.reply, given(changed()))
    expect(reads()).toHaveLength(1)
    await pass(2999)
    expect(reads()).toHaveLength(1)
    await pass(1)
    expect(reads()).toHaveLength(2)
    await pass(9000)
    expect(reads()).toHaveLength(2)
    slow.give(given(changed()))
    await pass(3000)
    expect(reads()).toHaveLength(3)

    const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
    document.dispatchEvent(new Event('visibilitychange'))
    await pass(9000)
    expect(reads()).toHaveLength(3)
    visibility.mockReturnValue('visible')
    document.dispatchEvent(new Event('visibilitychange'))
    await settle()
    expect(reads()).toHaveLength(4)

    showTab(tabKey(S('S1')))
    await pass(9000)
    expect(reads()).toHaveLength(4)
    showTab(tabKey(diff()))
    await settle()
    expect(reads()).toHaveLength(5)
    await closeTab(tabKey(diff()))
    await pass(9000)
    expect(reads()).toHaveLength(5)
  })

  it('an update keeps the place', async () => {
    const more = changed()
    more.rows.push({ kind: 'add', text: 'more', old: null, new: 10 })
    await showing(
      diff(),
      given(changed()),
      given(changed()),
      given(more),
      error(424, 'GIT_UNREADABLE', 'fatal: bad object'),
      given(more),
    )
    const scroller = body().element
    scroller.scrollTop = 120
    const elements = () => body().findAll('[data-row]').map((r) => r.element)
    const before = elements()
    const drawn = new MutationObserver(() => {})
    drawn.observe(scroller, { childList: true, subtree: true, characterData: true, attributes: true })
    await pass(3000)
    expect(reads()).toHaveLength(2)
    expect(drawn.takeRecords()).toEqual([])
    expect(elements().every((e, i) => e === before[i])).toBe(true)

    await pass(3000)
    expect(rowsShown()).toHaveLength(5)
    expect(body().element).toBe(scroller)
    expect(scroller.scrollTop).toBe(120)
    await pass(3000)
    expect(message()).toBe("Can't read git: fatal: bad object")
    await pass(3000)
    expect(rowsShown()).toHaveLength(5)
  })

  it('the Hub does not answer', async () => {
    await showing(diff(), given(changed()), 'pending', 'network-error', given(without('noLines')))
    await pass(3000)
    expect(reads()).toHaveLength(2)
    await pass(40_000)
    expect(rowsShown()).toHaveLength(4)
    expect(session.phase).toBe('ready')
    await pass(3000)
    expect(reads().length).toBeGreaterThanOrEqual(3)
    expect(session.phase).toBe('ready')
    await pass(3000)
    expect(message()).toBe('No lines changed.')
  })

  it('another machine does not answer in time', async () => {
    const there = diff({ machine: 'm1' })
    await showing(there, given(changed()), 'network-error')
    await pass(3000)
    expect(reads()).toHaveLength(2)
    expect(rowsShown()).toHaveLength(4)
    expect(message()).toBeNull()
  })
})
