// The files panel (PRD-37 C5): the machine list, the root and how it changes, Places, the tree
// and its keys, downloads, what a machine's state shows instead, and errors.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { iconPaths } from '../src/components/ui/icons'
import { downloadUrl, type DirEntry } from '../src/files/api'
import { panelState, panes, reveal, setMachine, setRoot } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { texts } from '../src/texts'
import { ui } from '../src/ui'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { activeTab } from '../src/workspace/tabs'
import {
  answer,
  calls,
  error,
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

useFakeCore()

function setWidth(value: number) {
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })
  window.dispatchEvent(new Event('resize'))
}

beforeEach(() => {
  resetRightPanel()
  resetTree()
})
afterEach(() => {
  setWidth(1024)
  closeRightPanel()
})

const at = (m: string) => (m === 'local' ? '' : `/api/machines/${m}`)
const LIST = (path: string, offset = 0, m = 'local') =>
  `GET ${at(m)}/api/files/list?path=${encodeURIComponent(path)}&offset=${offset}`
const STAT = 'POST /api/files/stat'
const WATCH = 'POST /api/files/watch'
const REMOTE_STAT = 'POST /api/machines/m1/api/files/stat'
const LINK = 'POST /api/files/link'

/** The first piece of the text file `path`, which its tab reads once it shows (PRD37-S7). */
function servedFile(path: string) {
  answer(`GET /api/files/content?path=${encodeURIComponent(path)}&offset=0`, {
    status: 200,
    headers: { 'X-File-Size': '1', 'X-File-Mtime': '1', 'X-File-Kind': 'text', 'X-File-Encoding': 'utf-8' },
    raw: new TextEncoder().encode('x'),
  })
}

const dir = (name: string, hidden = false): DirEntry => ({ name, kind: 'dir', hidden })
const file = (name: string, hidden = false): DirEntry => ({ name, kind: 'file', hidden })
const files = (from: number, to: number) =>
  Array.from({ length: to - from }, (_, i) => file(`f${from + i}`))

const page = (
  path: string,
  entries: DirEntry[],
  over: { parent?: string | null; roots?: string[]; total?: number; mtime?: number } = {},
) => ({
  status: 200,
  body: {
    path,
    parent: over.parent === undefined ? '/' : over.parent,
    roots: over.roots ?? ['/'],
    total: over.total ?? entries.length,
    offset: 0,
    entries,
    mtime: over.mtime ?? 1,
  },
})
const stat = (...items: unknown[]) => ({ status: 200, body: { items } })
/** The first stat of the watch once folder `path` is read: unchanged since. */
const start = (path: string, mtime = 1) => stat({ path, kind: 'dir', mtime })
const watching = (...paths: string[]) => ({
  status: 200,
  body: { lease: 'L1', watching: paths, fallback: [] },
})

const S1 = sessionOf('S1', { cwd: '/w/p' })
const P = page('/w/p', [dir('docs'), file('.env', true), file('README.md')], { parent: '/w' })

const m1: MachineView = {
  id: 'm1',
  name: 'box',
  target: 'wc@box',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.7.0',
  remoteApi: 1,
  features: ['files'],
}
const agent = (id: string) => ({
  id,
  name: id,
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
})

function signedInWith(
  sessions: Session[],
  machines: MachineView[] = [],
  extra: Record<string, unknown> = {},
) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [], ...extra } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  answer(WATCH, watching('/w/p'))
  answer(STAT, start('/w/p'))
}

/** Machine m1 as `over` says, holding conversation S9 in `/r/x`. */
function remote(over: Partial<MachineView> = {}, extra: Record<string, unknown> = {}) {
  signedInWith([S1], [{ ...m1, ...over }], extra)
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S9', { cwd: '/r/x' })], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [agent('A9')] } })
  answer('GET /api/machines/m1/api/sessions/S9/items', 'pending')
  answer('POST /api/machines/m1/api/files/watch', watching('/r/x'))
  answer(REMOTE_STAT, start('/r/x'))
}

/** The event socket open, as the core says hello. */
async function hello(machines: Record<string, string> = { m1: 'Ra' }) {
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines },
  })
  await settle()
}
let seq = 0
async function machineEvent(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}

async function openPanel(path = '/sessions/S1') {
  await open(path)
  openRightPanel()
  await settle()
}

const byTest = (t: string) => wrapper.find(`[data-test=${t}]`)
const rows = () => wrapper.findAll('[data-test=tree-row]')
const names = () => rows().map((r) => r.get('[data-test=tree-name]').text())
const rowOf = (path: string) =>
  wrapper.get(`[data-test=tree-row][data-path="${path.replace(/\\/g, '\\\\')}"]`)
/** The item `label` of row `path`'s menu, opened with its "⋯" button (PRD-38 decision 30). */
async function menuItemOf(path: string, label: string) {
  await rowOf(path).get('[data-test=tree-menu]').trigger('click')
  await settle()
  const item = wrapper
    .findAll('[data-test=row-menu] [role=menuitem]')
    .find((i) => i.text() === label)
  if (!item) throw new Error(`no menu item ${label}`)
  return item
}
const where = () => panes.main.location
const listed = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key).length
const pathField = () => wrapper.get('[data-test=panel-path]')

async function typePath(text: string) {
  await pathField().setValue(text)
  await pathField().trigger('keydown', { key: 'Enter' })
  await settle()
}

describe('the machine list (V11)', () => {
  it('this computer first, then every machine with its state; only connected ones can be picked', async () => {
    signedInWith(
      [S1],
      [
        m1,
        { ...m1, id: 'm2', name: 'two', state: 'connecting' },
        { ...m1, id: 'm3', name: 'three', state: 'offline' },
      ],
    )
    answer(LIST('/w/p'), P)
    await openPanel()
    await hello()
    const options = () => wrapper.findAll('[data-test=panel-machine] li[role=option]')
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    expect(options().map((o) => o.findAll('span span').map((s) => s.text()))).toEqual([
      ['This computer'],
      ['box', 'Connected'],
      ['two', 'Connecting…'],
      ['three', 'Offline'],
    ])
    expect(options().map((o) => o.attributes('aria-disabled'))).toEqual([
      undefined,
      undefined,
      'true',
      'true',
    ])
    await options()[3]!.trigger('mousedown')
    expect(where()?.machine).toBe('local')

    await machineEvent('machine.removed', { id: 'm3', name: 'three' })
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    expect(options().map((o) => o.findAll('span span')[0]!.text())).toEqual([
      'This computer',
      'box',
      'two',
    ])

    const slow = later()
    answer(LIST('~', 0, 'm1'), slow.reply)
    await options()[1]!.trigger('mousedown')
    expect(where()).toEqual({ machine: 'm1', root: '~', expanded: [] })
    await settle()
    expect(listed(LIST('~', 0, 'm1'))).toBe(1)
    expect(wrapper.get('[data-test=panel-machine] button').text()).toBe('box')
  })
})

describe('the tree (V12, V16, V18)', () => {
  it('a row is an icon and a name; folders open in place, a file opens as a tab', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), P)
    answer(LIST('/w/p/docs'), page('/w/p/docs', [file('x.md')], { parent: '/w/p' }))
    answer(LINK, { status: 200, body: { code: 'c1' } })
    servedFile('/w/p/README.md')
    await openPanel()
    expect(names()).toEqual(['docs', '.env', 'README.md'])
    const docs = rowOf('/w/p/docs')
    expect(docs.attributes('aria-expanded')).toBe('false')
    const icons = (path: string) =>
      rowOf(path)
        .get('[data-test=tree-item]')
        .findAll('svg')
        .map((s) => s.element.innerHTML.replace(/><\/path>/g, '/>'))
    expect(icons('/w/p/docs')).toEqual([iconPaths.chevron, iconPaths.folder])
    expect(icons('/w/p/README.md')).toEqual([iconPaths.file])
    expect(rowOf('/w/p/.env').get('[data-test=tree-name]').classes()).toContain('text-muted')
    expect(rowOf('/w/p/README.md').get('[data-test=tree-name]').classes()).not.toContain(
      'text-muted',
    )

    await docs.get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(listed(LIST('/w/p/docs'))).toBe(1)
    expect(names()).toEqual(['docs', 'x.md', '.env', 'README.md'])
    expect(rowOf('/w/p/docs').attributes('aria-expanded')).toBe('true')
    expect(rowOf('/w/p/docs/x.md').attributes('aria-level')).toBe('2')
    await rowOf('/w/p/docs').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(names()).toEqual(['docs', '.env', 'README.md'])

    await rowOf('/w/p/README.md').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(activeTab.value).toEqual({ kind: 'file', machine: 'local', path: '/w/p/README.md' })
  })

  it('empty is not loading (V16)', async () => {
    const slow = later()
    signedInWith([S1])
    answer(LIST('/w/p'), slow.reply)
    answer(LIST('/w/p/e'), page('/w/p/e', [], { parent: '/w/p' }))
    await openPanel()
    expect(byTest('tree-loading').text()).toBe('Loading…')
    expect(byTest('tree-empty').exists()).toBe(false)
    slow.give(page('/w/p', [dir('e')], { parent: '/w' }))
    await settle()
    expect(byTest('tree-loading').exists()).toBe(false)
    await rowOf('/w/p/e').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(byTest('tree-empty').text()).toBe('This folder is empty.')

    setRoot(panes.main, '/w/p/e')
    await settle()
    expect(rows()).toHaveLength(0)
    expect(byTest('tree-empty').text()).toBe('This folder is empty.')
  })

  it('every file and folder downloads (V18)', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), P)
    await openPanel()
    const readme = await menuItemOf('/w/p/README.md', 'Download')
    expect(readme.element.tagName).toBe('A')
    expect(readme.attributes('href')).toBe(downloadUrl('local', '/w/p/README.md'))
    expect(readme.attributes()).toHaveProperty('download')
    const docs = await menuItemOf('/w/p/docs', 'Download as zip')
    expect(docs.attributes('href')).toBe(downloadUrl('local', '/w/p/docs'))
    // In the row's menu, not in the row's button.
    expect(rowOf('/w/p/docs').get('[data-test=tree-item]').find('a').exists()).toBe(false)
  })

  it("another machine's downloads go through it (V18)", async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('a.txt')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    expect((await menuItemOf('/r/x/a.txt', 'Download')).attributes('href')).toBe(
      '/api/machines/m1/api/files/download?path=%2Fr%2Fx%2Fa.txt',
    )
  })
})

describe('marking a file (V7)', () => {
  it('marks its row where the tree shows it, and moves nothing', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', [dir('docs'), file('a.md'), file('README.md')], { parent: '/w' }))
    answer(LINK, { status: 200, body: { code: 'c1' } })
    servedFile('/w/p/a.md')
    await openPanel()
    const marked = () => rows().filter((r) => r.attributes('aria-selected') === 'true')
    reveal('local', '/w/p/README.md')
    await settle()
    expect(marked().map((r) => r.attributes('data-path'))).toEqual(['/w/p/README.md'])
    expect(rowOf('/w/p/README.md').attributes()).toHaveProperty('data-revealed')

    for (const [m, path] of [
      ['local', '/w/p/docs/x.md'],
      ['m1', '/w/p/README.md'],
      ['local', '/elsewhere/a.md'],
    ] as const) {
      reveal(m, path)
      await settle()
      expect(marked()).toHaveLength(0)
      expect(where()).toEqual({ machine: 'local', root: '/w/p', expanded: [] })
    }

    await rowOf('/w/p/a.md').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(activeTab.value?.kind).toBe('file')
    expect(marked().map((r) => r.attributes('data-path'))).toEqual(['/w/p/a.md'])
    await router.push('/sessions/S1')
    await settle()
    expect(marked()).toHaveLength(0)
  })
})

describe('late answers (V9)', () => {
  it('an old root answering late does not replace the new one', async () => {
    const slow = later()
    signedInWith([sessionOf('S1', { cwd: '/a' })])
    answer(LIST('/a'), slow.reply)
    answer(LIST('/b'), page('/b', [file('b.txt')]))
    answer(STAT, start('/b'))
    await openPanel()
    setRoot(panes.main, '/b')
    await settle()
    slow.give(page('/a', [file('a.txt')]))
    await settle()
    expect(names()).toEqual(['b.txt'])
  })

  it('nor after picking another machine', async () => {
    const slow = later()
    remote()
    answer(LIST('/w/p'), slow.reply)
    answer(LIST('~', 0, 'm1'), page('/home/r', [file('r.txt')], { parent: '/home' }))
    answer(REMOTE_STAT, start('/home/r'))
    await openPanel()
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    await wrapper.findAll('[data-test=panel-machine] li[role=option]')[1]!.trigger('mousedown')
    await settle()
    slow.give(P)
    await settle()
    expect(names()).toEqual(['r.txt'])
    expect(where()).toEqual({ machine: 'm1', root: '/home/r', expanded: [] })
  })
})

describe('changing the root (V13)', () => {
  it('typing a path, up one level and Set as root', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), P)
    answer(STAT, start('/w/p'), start('/w/q', 2), start('/w/q', 2))
    answer(LIST('/w/q'), page('/w/q', [file('q.md')], { parent: '/w', mtime: 2 }))
    answer(LIST('/w'), page('/w', [dir('p'), dir('q')], { parent: '/' }))
    answer(LIST('/'), page('/', [dir('w')], { parent: null }))
    await openPanel()
    expect((pathField().element as HTMLInputElement).value).toBe('/w/p')
    expect(byTest('panel-drive').exists()).toBe(false)

    await typePath('/w/q')
    expect(
      calls.filter((c) => c.path === '/api/files/stat').map((c) => JSON.parse(c.body!)),
    ).toEqual([{ paths: ['/w/p'] }, { paths: ['/w/q'] }, { paths: ['/w/q'] }])
    expect(where()).toEqual({ machine: 'local', root: '/w/q', expanded: [] })
    expect((pathField().element as HTMLInputElement).value).toBe('/w/q')
    expect(names()).toEqual(['q.md'])

    const up = () => wrapper.get('[data-test=panel-up]')
    expect(up().attributes('aria-label')).toBe('Up one level')
    await up().trigger('click')
    await settle()
    expect(where()).toEqual({ machine: 'local', root: '/w', expanded: ['/w/q'] })
    expect(names()).toEqual(['p', 'q', 'q.md'])

    await up().trigger('click')
    await settle()
    expect(where()).toEqual({ machine: 'local', root: '/', expanded: ['/w/q', '/w'] })
    expect(up().attributes()).toHaveProperty('disabled')

    const setAsRoot = await menuItemOf('/w', 'Set as root')
    await setAsRoot.trigger('click')
    await settle()
    expect(where()).toEqual({ machine: 'local', root: '/w', expanded: ['/w/q'] })

    // Enter is the only way to go, so a phone's keyboard says it goes.
    expect(pathField().attributes('enterkeyhint')).toBe('go')
    expect(byTest('panel-go').exists()).toBe(false)
    await typePath('/w/q')
    expect(where()?.root).toBe('/w/q')
  })

  it('a machine with drives lists them below the path; one closes every folder', async () => {
    answer('GET /api/hub', { status: 200, body: { api: 1, version: '0.8.0', pid: 1, os: 'windows' } })
    signedInWith([sessionOf('S1', { cwd: 'C:\\w' })])
    answer(
      LIST('C:\\w'),
      page('C:\\w', [dir('a')], { parent: 'C:\\', roots: ['C:\\', 'D:\\'] }),
    )
    answer(LIST('C:\\w\\a'), page('C:\\w\\a', [], { parent: 'C:\\w', roots: ['C:\\', 'D:\\'] }))
    answer(LIST('D:\\'), page('D:\\', [], { parent: null, roots: ['C:\\', 'D:\\'] }))
    answer(STAT, start('C:\\w'))
    await openPanel()
    await rowOf('C:\\w\\a').get('[data-test=tree-item]').trigger('click')
    await settle()
    const drives = wrapper.findAll('[data-test=panel-drive]')
    expect(drives.map((d) => d.text())).toEqual(['C:\\', 'D:\\'])
    expect(drives[0]!.element.parentElement!.getAttribute('aria-label')).toBe('Drives')
    await drives[1]!.trigger('click')
    await settle()
    expect(where()).toEqual({ machine: 'local', root: 'D:\\', expanded: [] })
  })
})

describe('a path typed while things change', () => {
  it('still applies once the root is read as the machine spells it', async () => {
    const home = later()
    const typed = later()
    signedInWith([])
    answer(LIST('~'), home.reply)
    answer(STAT, typed.reply, start('/w/q', 2))
    answer(LIST('/w/q'), page('/w/q', [], { parent: '/w', mtime: 2 }))
    await openPanel('/')
    await typePath('/w/q')
    home.give(page('/home/u', [], { parent: '/home' }))
    await settle()
    expect(where()?.root).toBe('/home/u')
    typed.give(stat({ path: '/w/q', kind: 'dir', mtime: 2 }))
    await settle()
    expect(where()?.root).toBe('/w/q')
  })

  it('is dropped once another conversation is shown', async () => {
    const typed = later()
    signedInWith([S1, sessionOf('S2', { cwd: '/w/s' })])
    answer(LIST('/w/p'), P)
    answer(LIST('/w/s'), page('/w/s', [], { parent: '/w' }))
    answer(STAT, start('/w/p'), typed.reply, start('/w/s'))
    await openPanel()
    await typePath('/w/q')
    await router.push('/sessions/S2')
    await settle()
    typed.give(stat({ path: '/w/q', kind: 'dir', mtime: 2 }))
    await settle()
    expect(panelState.owner).toBe('local/S2')
    expect(where()).toEqual({ machine: 'local', root: '/w/s', expanded: [] })
  })

  it('what is being typed stays as the root is read', async () => {
    const home = later()
    signedInWith([])
    answer(LIST('~'), home.reply)
    answer(STAT, start('/home/u'))
    await openPanel('/')
    expect((pathField().element as HTMLInputElement).value).toBe('~')
    await pathField().setValue('/w/half')
    home.give(page('/home/u', [], { parent: '/home' }))
    await settle()
    expect(where()?.root).toBe('/home/u')
    expect((pathField().element as HTMLInputElement).value).toBe('/w/half')
  })
})

describe('typing a file (V14)', () => {
  const S = sessionOf('S1', { cwd: '/home/u' })

  it('opens it, its folder the root and its row marked', async () => {
    signedInWith([S])
    answer(LIST('/home/u'), page('/home/u', [dir('p')], { parent: '/home' }))
    answer(
      STAT,
      start('/home/u'),
      stat({ path: '/home/u/p/a.md', kind: 'file', size: 1, mtime: 3 }),
      start('/home/u/p', 3),
    )
    answer(LIST('/home/u/p'), page('/home/u/p', [file('a.md')], { parent: '/home/u', mtime: 3 }))
    answer(LINK, { status: 200, body: { code: 'c1' } })
    servedFile('/home/u/p/a.md')
    await openPanel()
    await typePath('~/p/a.md')
    expect(where()?.root).toBe('/home/u/p')
    expect(activeTab.value).toEqual({ kind: 'file', machine: 'local', path: '/home/u/p/a.md' })
    expect(rowOf('/home/u/p/a.md').attributes('aria-selected')).toBe('true')
  })

  it('on a narrow screen, a file closes the drawer and a folder does not', async () => {
    setScreenWidth(375)
    setWidth(375)
    signedInWith([S])
    answer(LIST('/home/u'), page('/home/u', [dir('p')], { parent: '/home' }))
    answer(LIST('/home/u/p'), page('/home/u/p', [file('a.md')], { parent: '/home/u', mtime: 3 }))
    // The watch's first stat, again once the folder opened is read, then the path typed.
    answer(
      STAT,
      start('/home/u'),
      start('/home/u'),
      stat({ path: '/home/u/p/a.md', kind: 'file', size: 1, mtime: 3 }),
      start('/home/u/p', 3),
    )
    answer(LINK, { status: 200, body: { code: 'c1' } })
    servedFile('/home/u/p/a.md')
    await openPanel()
    expect(ui.rightDrawer).toBe(true)
    await rowOf('/home/u/p').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(ui.rightDrawer).toBe(true)
    await typePath('~/p/a.md')
    expect(ui.rightDrawer).toBe(false)
    expect(activeTab.value?.kind).toBe('file')
  })
})

describe('a path that cannot be opened (V15, V28)', () => {
  it('says why and leaves the panel where it was', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), P)
    const missing = (path: string) => stat({ path, kind: 'missing' })
    answer(
      STAT,
      start('/w/p'),
      missing('/nope'),
      missing('rel'),
      missing('/locked'),
      start('/w/p'),
    )
    answer(LIST('/nope'), error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'))
    answer(
      LIST('rel'),
      error(400, 'DIR_NOT_ABSOLUTE', 'Enter a full path, such as C:\\Users\\you or ~/projects.'),
    )
    answer(LIST('/locked'), error(400, 'DIR_UNREADABLE', 'Cannot open that folder.'))
    answer(LIST('/w'), page('/w', [dir('p')], { parent: '/' }))
    await openPanel()

    await typePath('/nope')
    const err = () => byTest('panel-error')
    expect(err().text()).toBe('That folder does not exist.')
    expect(err().attributes('role')).toBe('alert')
    expect(where()).toEqual({ machine: 'local', root: '/w/p', expanded: [] })
    expect(names()).toEqual(['docs', '.env', 'README.md'])
    expect((pathField().element as HTMLInputElement).value).toBe('/nope')

    await typePath('rel')
    expect(err().text()).toBe('Enter a full path, such as C:\\Users\\you or ~/projects.')
    await typePath('/locked')
    expect(err().text()).toBe('Cannot open that folder.')
    expect(byTest('unreachable').exists()).toBe(false)

    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    expect(where()?.root).toBe('/w')
    expect(err().exists()).toBe(false)
  })

  it('a root that cannot be opened says why, and up one level still works', async () => {
    signedInWith([sessionOf('S1', { cwd: '/w/gone' }), sessionOf('S2', { cwd: '/' })])
    answer(LIST('/w/gone'), error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'))
    answer(LIST('/w'), page('/w', [dir('p')], { parent: '/' }))
    answer(LIST('/'), error(400, 'DIR_UNREADABLE', 'Cannot open that folder.'))
    answer(STAT, stat({ path: '/w/gone', kind: 'missing' }))
    await openPanel()
    expect(byTest('panel-error').text()).toBe('That folder does not exist.')
    expect(byTest('panel-retry').exists()).toBe(false)
    expect(wrapper.get('[data-test=tree]').text()).toBe('')
    const up = () => wrapper.get('[data-test=panel-up]')
    await up().trigger('click')
    await settle()
    expect(where()?.root).toBe('/w')
    expect(names()).toEqual(['p'])

    await router.push('/sessions/S2')
    await settle()
    expect(byTest('panel-error').text()).toBe('Cannot open that folder.')
    expect(up().attributes()).toHaveProperty('disabled')
  })
})

describe('a home folder read on Retry', () => {
  it('shows its path, so up one level keeps it open', async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [], { parent: '/r' }))
    answer(LIST('~', 0, 'm1'), { status: 502 }, page('/home/r', [], { parent: '/home' }))
    answer(LIST('/home', 0, 'm1'), page('/home', [dir('r')], { parent: '/' }))
    answer(REMOTE_STAT, start('/r/x'))
    await openPanel('/m/m1/sessions/S9')
    setMachine(panes.main, 'm1')
    await settle()
    await wrapper.get('[data-test=panel-retry]').trigger('click')
    await settle()
    expect(where()?.root).toBe('/home/r')
    expect((pathField().element as HTMLInputElement).value).toBe('/home/r')
    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    expect(where()).toEqual({ machine: 'm1', root: '/home', expanded: ['/home/r'] })
    expect(rowOf('/home/r').attributes('aria-expanded')).toBe('true')
  })
})

describe('a root in error while watched', () => {
  it('one that is there but cannot be read is read once, not over and over', async () => {
    signedInWith([sessionOf('S1', { cwd: '/root' })])
    answer(LIST('/root'), error(400, 'DIR_UNREADABLE', 'Cannot open that folder.'))
    answer(STAT, start('/root'))
    await openPanel()
    await settle()
    await settle()
    expect(listed(LIST('/root'))).toBe(1)
    expect(byTest('panel-error').text()).toBe('Cannot open that folder.')
  })

  it('one that was not there is read once it is', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'), P)
    answer(STAT, start('/w/p'))
    await openPanel()
    await settle()
    expect(listed(LIST('/w/p'))).toBe(2)
    expect(byTest('panel-error').exists()).toBe(false)
    expect(names()).toEqual(['docs', '.env', 'README.md'])
  })
})

describe('the window growing taller', () => {
  it('draws the rows that come into view', async () => {
    const tall = window.innerHeight
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', files(0, 300), { parent: '/w' }))
    await openPanel()
    const before = rows().length
    try {
      Object.defineProperty(window, 'innerHeight', { value: tall * 3, configurable: true })
      window.dispatchEvent(new Event('resize'))
      await settle()
      expect(rows().length).toBeGreaterThan(before + 20)
    } finally {
      Object.defineProperty(window, 'innerHeight', { value: tall, configurable: true })
      window.dispatchEvent(new Event('resize'))
    }
  })
})

describe('a forward that timed out (V29)', () => {
  it('is a read error with Retry, not offline, and not tried again by itself', async () => {
    remote()
    answer(
      LIST('/r/x', 0, 'm1'),
      { status: 502 },
      page('/r/x', [dir('sub')], { parent: '/r' }),
    )
    answer(LIST('/r/x/sub', 0, 'm1'), { status: 502 }, page('/r/x/sub', [file('s.txt')]))
    await openPanel('/m/m1/sessions/S9')
    expect(byTest('panel-error').text()).toContain(texts.machineUnreachable)
    expect(byTest('panel-offline').exists()).toBe(false)
    await settle()
    expect(listed(LIST('/r/x', 0, 'm1'))).toBe(1)

    await wrapper.get('[data-test=panel-retry]').trigger('click')
    await settle()
    expect(listed(LIST('/r/x', 0, 'm1'))).toBe(2)
    expect(byTest('panel-error').exists()).toBe(false)
    expect(names()).toEqual(['sub'])

    await rowOf('/r/x/sub').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(byTest('tree-error').text()).toContain(texts.machineUnreachable)
    expect(listed(LIST('/r/x/sub', 0, 'm1'))).toBe(1)
    await wrapper.get('[data-test=tree-retry]').trigger('click')
    await settle()
    expect(listed(LIST('/r/x/sub', 0, 'm1'))).toBe(2)
    expect(names()).toEqual(['sub', 's.txt'])
  })
})

describe('Places (V17)', () => {
  const recent = (...folders: unknown[]) => ({ status: 200, body: { folders } })

  it("the home folder, then the agents' recent folders as one list", async () => {
    signedInWith([sessionOf('S1', { cwd: '/home/u' })])
    answer('GET /api/agents', { status: 200, body: { agents: [agent('A1'), agent('A2')] } })
    answer(LIST('/home/u'), page('/home/u', [], { parent: '/home' }))
    answer(
      'GET /api/agents/A1/recent-folders',
      recent({ path: '/w/a', used: 5 }, { path: '/home/u', used: 9 }),
    )
    answer(
      'GET /api/agents/A2/recent-folders',
      recent(
        { path: '/w/a', used: 7 },
        { path: '/w/b', used: 6 },
        ...Array.from({ length: 10 }, (_, i) => ({ path: `/w/x${i}`, used: 0 })),
      ),
    )
    // The watch's first stat, the home folder, then the watch again.
    answer(STAT, start('/home/u'), stat({ path: '/home/u', kind: 'dir', mtime: 1 }), start('/home/u'))
    answer(LIST('/w/a'), page('/w/a', [], { parent: '/w' }))
    await openPanel()
    const button = wrapper.get('[data-test=panel-places]')
    expect(button.attributes('aria-label')).toBe('Places')
    await button.trigger('click')
    await settle()
    const menu = () => wrapper.get('[data-test=places-menu]')
    expect(menu().get('[data-test=place-home]').text()).toBe('Home/home/u')
    const items = menu().findAll('[data-test=place-recent]')
    expect(items.map((i) => i.attributes('data-tip'))).toEqual([
      '/w/a',
      '/w/b',
      ...Array.from({ length: 8 }, (_, i) => `/w/x${i}`),
    ])
    expect(items[0]!.get('[data-test=place-name]').text()).toBe('a')
    expect(items[0]!.get('[data-test=place-parent]').text()).toBe('/w')

    await items[0]!.trigger('click')
    await settle()
    expect(where()).toEqual({ machine: 'local', root: '/w/a', expanded: [] })
    expect(menu().attributes('popover')).toBe('manual')
  })

  it('an agent whose folders cannot be read counts as none', async () => {
    signedInWith([sessionOf('S1', { cwd: '/home/u' })])
    answer('GET /api/agents', {
      status: 200,
      body: { agents: [agent('A1'), agent('A2'), agent('A3')] },
    })
    answer(LIST('/home/u'), page('/home/u', [], { parent: '/home' }))
    answer('GET /api/agents/A1/recent-folders', 'network-error')
    answer('GET /api/agents/A3/recent-folders', { status: 500 })
    answer('GET /api/agents/A2/recent-folders', recent({ path: '/w/b', used: 6 }))
    answer(STAT, start('/home/u'), stat({ path: '/home/u', kind: 'dir', mtime: 1 }), start('/home/u'))
    await openPanel()
    await wrapper.get('[data-test=panel-places]').trigger('click')
    await settle()
    const items = wrapper.findAll('[data-test=place-recent]')
    expect(items.map((i) => i.attributes('data-tip'))).toEqual(['/w/b'])
    expect(byTest('unreachable').exists()).toBe(false)

    await wrapper.get('[data-test=place-home]').trigger('click')
    await settle()
    expect(where()).toEqual({ machine: 'local', root: '/home/u', expanded: [] })
  })

  it("another machine's are read from it alone", async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [], { parent: '/r' }))
    answer(
      REMOTE_STAT,
      start('/r/x'),
      stat({ path: '/home/r', kind: 'dir', mtime: 1 }),
      start('/r/x'),
    )
    answer(
      'GET /api/machines/m1/api/agents/A9/recent-folders',
      { status: 200, body: { folders: [{ path: '/r/y', used: 3 }] } },
    )
    await openPanel('/m/m1/sessions/S9')
    await wrapper.get('[data-test=panel-places]').trigger('click')
    await settle()
    expect(wrapper.findAll('[data-test=place-recent]').map((i) => i.attributes('data-tip'))).toEqual([
      '/r/y',
    ])
    const asked = calls.filter((c) => c.path.endsWith('/recent-folders')).map((c) => c.path)
    expect(asked).toEqual(['/api/machines/m1/api/agents/A9/recent-folders'])
  })
})

describe('a big folder (V19)', () => {
  it('draws only the rows in view, and reads the next page as it scrolls there', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', files(0, 2000), { parent: '/w', total: 20000 }))
    answer(LIST('/w/p', 2000), 'pending')
    await openPanel()
    expect(rows().length).toBeGreaterThan(0)
    expect(rows().length).toBeLessThan(100)
    const tree = wrapper.get('[data-test=tree]').element as HTMLElement
    tree.scrollTop = 1000 * 28
    tree.dispatchEvent(new Event('scroll'))
    await settle()
    expect(names()).toContain('f1000')
    expect(names()).not.toContain('f0')
    expect(rows().length).toBeLessThan(100)
    expect(listed(LIST('/w/p', 2000))).toBe(0)
    tree.scrollTop = 2000 * 28 - 768
    tree.dispatchEvent(new Event('scroll'))
    await settle()
    expect(listed(LIST('/w/p', 2000))).toBe(1)
  })
})

describe('scrolling away from the row with the focus', () => {
  const tree = () => wrapper.get('[data-test=tree]').element as HTMLElement
  const scrollTo = async (top: number) => {
    tree().scrollTop = top
    tree().dispatchEvent(new Event('scroll'))
    await settle()
  }
  const drawnOrder = () => rows().map((r) => Number(r.attributes('data-index')))

  it('keeps that row drawn in its place among the others, and the scroll where it is', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', [dir('a'), ...files(1, 500)], { parent: '/w' }))
    answer(LIST('/w/p/a'), page('/w/p/a', [file('a1')], { parent: '/w/p' }))
    await openPanel()
    const item = rowOf('/w/p/a').get('[data-test=tree-item]')
    ;(item.element as HTMLElement).focus()
    await item.trigger('click')
    await settle()
    expect(rowOf('/w/p/a').attributes('aria-expanded')).toBe('true')

    await scrollTo(200 * 28)
    expect(drawnOrder()[0]).toBe(0)
    expect(drawnOrder()).toEqual([...drawnOrder()].sort((a, b) => a - b))
    expect(document.activeElement).toBe(rowOf('/w/p/a').get('[data-test=tree-item]').element)
    expect(tree().scrollTop).toBe(200 * 28)
  })

  it('after Set as root, does not give the focus to the row now where the old one was', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', [...files(0, 5), dir('sub')], { parent: '/w' }))
    answer(LIST('/w/p/sub'), page('/w/p/sub', files(100, 400), { parent: '/w/p' }))
    await openPanel()
    const item = rowOf('/w/p/sub').get('[data-test=tree-item]')
    ;(item.element as HTMLElement).focus()
    await item.trigger('click')
    await settle()

    const setAsRoot = await menuItemOf('/w/p/sub', 'Set as root')
    await setAsRoot.trigger('click')
    await settle()
    expect(where()?.root).toBe('/w/p/sub')
    const active = (document.activeElement as HTMLElement).closest('[data-test=tree-row]')
    expect(active?.getAttribute('data-path') ?? null).not.toBe('/w/p/sub/f105')

    await scrollTo(150 * 28)
    expect(tree().scrollTop).toBe(150 * 28)
  })

  it('a marked file comes into view once, not again as a folder above it opens', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', [dir('a'), file('z.md')], { parent: '/w' }))
    answer(LIST('/w/p/a'), page('/w/p/a', files(0, 300), { parent: '/w/p' }))
    await openPanel()
    reveal('local', '/w/p/z.md')
    await settle()
    expect(tree().scrollTop).toBe(0)

    await rowOf('/w/p/a').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(rowOf('/w/p/a').attributes('aria-expanded')).toBe('true')
    expect(tree().scrollTop).toBe(0)
  })
})

describe('a next page that fails', () => {
  it('says why with Retry, and is not asked for over and over', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', files(0, 2000), { parent: '/w', total: 2500 }))
    answer(
      LIST('/w/p', 2000),
      error(400, 'DIR_UNREADABLE', 'Cannot open that folder.'),
      { status: 200, body: { ...page('/w/p', files(2000, 2500), { total: 2500 }).body, offset: 2000 } },
    )
    await openPanel()
    const tree = wrapper.get('[data-test=tree]').element as HTMLElement
    tree.scrollTop = 2000 * 28 - 768
    tree.dispatchEvent(new Event('scroll'))
    await settle()
    tree.scrollTop = 2000 * 28 - 700
    tree.dispatchEvent(new Event('scroll'))
    await settle()
    expect(listed(LIST('/w/p', 2000))).toBe(1)
    expect(byTest('tree-more').exists()).toBe(false)
    expect(byTest('tree-error').text()).toContain('Cannot open that folder.')

    await wrapper.get('[data-test=tree-retry]').trigger('click')
    await settle()
    expect(listed(LIST('/w/p', 2000))).toBe(2)
    expect(byTest('tree-error').exists()).toBe(false)
    tree.scrollTop = 2500 * 28 - 768
    tree.dispatchEvent(new Event('scroll'))
    await settle()
    expect(names()).toContain('f2499')
  })
})

describe('the keys (V20)', () => {
  it('move, open, close and pick, scrolling to the row', async () => {
    signedInWith([S1])
    answer(
      LIST('/w/p'),
      page('/w/p', [dir('a'), ...files(1, 2000)], { parent: '/w' }),
    )
    answer(LIST('/w/p/a'), page('/w/p/a', [file('a1')], { parent: '/w/p' }))
    answer(LINK, { status: 200, body: { code: 'c1' } })
    servedFile('/w/p/f1')
    await openPanel()
    const focusable = () => wrapper.findAll('[data-test=tree-item][tabindex="0"]')
    expect(focusable()).toHaveLength(1)
    const focused = () => (document.activeElement as HTMLElement).closest('[data-test=tree-row]')
    const press = async (key: string) => {
      const item = focusable()[0]!
      ;(item.element as HTMLElement).focus()
      await item.trigger('keydown', { key })
      await settle()
    }
    expect(focusable()[0]!.element.closest('[data-test=tree-row]')!.getAttribute('data-path')).toBe(
      '/w/p/a',
    )
    await press('ArrowDown')
    expect(focused()!.getAttribute('data-path')).toBe('/w/p/f1')
    await press('ArrowUp')
    expect(focused()!.getAttribute('data-path')).toBe('/w/p/a')
    await press('ArrowRight')
    expect(rowOf('/w/p/a').attributes('aria-expanded')).toBe('true')
    await press('ArrowRight')
    expect(focused()!.getAttribute('data-path')).toBe('/w/p/a/a1')
    await press('ArrowLeft')
    expect(focused()!.getAttribute('data-path')).toBe('/w/p/a')
    await press('ArrowLeft')
    expect(rowOf('/w/p/a').attributes('aria-expanded')).toBe('false')
    await press('Enter')
    expect(rowOf('/w/p/a').attributes('aria-expanded')).toBe('true')
    await press('Enter')
    expect(rowOf('/w/p/a').attributes('aria-expanded')).toBe('false')

    await press('End')
    const tree = wrapper.get('[data-test=tree]').element as HTMLElement
    expect(tree.scrollTop).toBeGreaterThanOrEqual(1999 * 28 - 768)
    expect(focused()!.getAttribute('data-path')).toBe('/w/p/f1999')
    expect(focusable()).toHaveLength(1)
    await press('Home')
    expect(tree.scrollTop).toBe(0)
    expect(focused()!.getAttribute('data-path')).toBe('/w/p/a')

    await press('ArrowDown')
    await press('Enter')
    expect(activeTab.value).toEqual({ kind: 'file', machine: 'local', path: '/w/p/f1' })
  })
})

describe("what a machine's state shows (V24, V26)", () => {
  const outside = (test: string) => {
    const tree = wrapper.get('[data-test=tree]').element
    const notice = wrapper.get(`[data-test=${test}]`).element
    expect(tree.contains(notice)).toBe(false)
  }

  it("a Hub that doesn't match: both versions and the update", async () => {
    remote(
      { compatible: false, remoteApi: 0, remoteVersion: '0.7.0' },
      { local: { version: '0.8.0', api: 1, update: null, hasUpdate: false } },
    )
    await openPanel('/m/m1/sessions/S9')
    expect(byTest('panel-incompatible').text()).toContain(
      texts.machineIncompatible('0.8.0', '0.7.0'),
    )
    outside('panel-incompatible')
    expect(byTest('panel-update-local').exists()).toBe(false)
    expect(calls.some((c) => c.path.includes('/files/list'))).toBe(false)
    await wrapper.get('[data-test=panel-update]').trigger('click')
    expect(wrapper.text()).toContain(texts.updateConfirmTitle)
  })

  it('an older Hub without files: its version and where to update it', async () => {
    remote({ features: undefined })
    await openPanel('/m/m1/sessions/S9')
    expect(byTest('panel-outdated').text()).toBe(
      'box runs Hub 0.7.0. Update it in Machines to browse its files.',
    )
    outside('panel-outdated')
    expect(byTest('panel-update').exists()).toBe(false)
    expect(calls.some((c) => c.path.includes('/files/list'))).toBe(false)
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    const box = wrapper.findAll('[data-test=panel-machine] li[role=option]')[1]!
    expect(box.attributes('aria-disabled')).toBe(undefined)
  })

  it("an older Hub whose version is not known", async () => {
    remote({ features: undefined, remoteVersion: null })
    await openPanel('/m/m1/sessions/S9')
    expect(byTest('panel-outdated').text()).toBe(
      `box runs Hub ${texts.versionUnknown}. Update it in Machines to browse its files.`,
    )
  })

  it('offline from the start: says so, reads nothing, the machine still picked', async () => {
    remote({ state: 'offline' })
    await openPanel('/m/m1/sessions/S9')
    expect(byTest('panel-offline').text()).toBe('box is offline.')
    outside('panel-offline')
    expect(calls.some((c) => c.path.includes('/files/list'))).toBe(false)
    expect(wrapper.get('[data-test=panel-machine] button').text()).toBe('box')
  })

  it('a root error sits outside the tree too', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'))
    answer(STAT, stat({ path: '/w/p', kind: 'missing' }))
    await openPanel()
    outside('panel-error')
  })
})

describe('keeping it current (V21, V22)', () => {
  let n = 0
  const changed = async (...paths: string[]) => {
    lastSocket().serverSend({
      machine: 'local',
      seq: ++n,
      type: 'files.changed',
      session: null,
      data: { paths },
    })
    await settle()
  }
  const watchBodies = () =>
    calls.filter((c) => `${c.method} ${c.path}` === WATCH).map((c) => JSON.parse(c.body!))

  it('a folder whose stat changed is read again, one that did not is not', async () => {
    signedInWith([S1])
    answer(
      LIST('/w/p'),
      page('/w/p', [dir('d'), file('a')], { parent: '/w', mtime: 10 }),
      page('/w/p', [dir('d'), file('a'), file('b')], { parent: '/w', mtime: 11 }),
    )
    answer(LIST('/w/p/d'), page('/w/p/d', [], { parent: '/w/p', mtime: 5 }))
    answer(
      STAT,
      start('/w/p', 10),
      stat({ path: '/w/p', kind: 'dir', mtime: 10 }, { path: '/w/p/d', kind: 'dir', mtime: 5 }),
      start('/w/p', 11),
    )
    await openPanel()
    await hello({})
    expect(watchBodies()[0]).toEqual({ paths: ['/w/p'] })
    expect(listed(LIST('/w/p'))).toBe(1)
    await rowOf('/w/p/d').get('[data-test=tree-item]').trigger('click')
    await settle()
    expect(watchBodies().at(-1)).toMatchObject({ paths: ['/w/p', '/w/p/d'] })
    expect(listed(LIST('/w/p'))).toBe(1)
    expect(listed(LIST('/w/p/d'))).toBe(1)

    await changed('/w/p')
    expect(listed(LIST('/w/p'))).toBe(2)
    expect(names()).toEqual(['d', 'a', 'b'])
    expect(where()?.expanded).toEqual(['/w/p/d'])

    closeRightPanel()
    await settle()
    answer(STAT, start('/w/p', 12))
    await changed('/w/p')
    expect(listed(LIST('/w/p'))).toBe(2)
  })

  it('the same mtime reads nothing', async () => {
    signedInWith([S1])
    answer(LIST('/w/p'), page('/w/p', [file('a')], { parent: '/w', mtime: 10 }))
    answer(STAT, start('/w/p', 10), start('/w/p', 10))
    await openPanel()
    await hello({})
    await changed('/w/p')
    expect(calls.filter((c) => c.path === '/api/files/stat')).toHaveLength(2)
    expect(listed(LIST('/w/p'))).toBe(1)
  })

  it('an open folder gone from its folder read again closes', async () => {
    signedInWith([S1])
    answer(
      LIST('/w/p'),
      page('/w/p', [dir('d'), file('a')], { parent: '/w', mtime: 10 }),
      page('/w/p', [file('a')], { parent: '/w', mtime: 11 }),
    )
    answer(LIST('/w/p/d'), page('/w/p/d', [], { parent: '/w/p', mtime: 5 }))
    answer(STAT, start('/w/p', 10), start('/w/p', 10), start('/w/p', 11))
    await openPanel()
    await hello({})
    await rowOf('/w/p/d').get('[data-test=tree-item]').trigger('click')
    await settle()
    await changed('/w/p')
    expect(names()).toEqual(['a'])
    expect(where()?.expanded).toEqual([])
  })

  it('the row at the top stays there as rows come above it, and does not move for rows below', async () => {
    const f = Array.from({ length: 100 }, (_, i) => file(`f${String(i).padStart(3, '0')}`))
    signedInWith([S1])
    answer(
      LIST('/w/p'),
      page('/w/p', f, { parent: '/w', mtime: 10 }),
      page('/w/p', [file('a1'), file('a2'), file('a3'), ...f], { parent: '/w', mtime: 11 }),
      page('/w/p', [file('a1'), file('a2'), file('a3'), ...f, file('z1'), file('z2'), file('z3')], {
        parent: '/w',
        mtime: 12,
      }),
    )
    answer(STAT, start('/w/p', 10), start('/w/p', 11), start('/w/p', 12))
    await openPanel()
    await hello({})
    const tree = wrapper.get('[data-test=tree]').element as HTMLElement
    tree.scrollTop = 50 * 28
    tree.dispatchEvent(new Event('scroll'))
    await settle()
    const top = () =>
      wrapper
        .get(`[data-index="${Math.ceil(tree.scrollTop / 28)}"]`)
        .attributes('data-path')
    expect(top()).toBe('/w/p/f050')

    await changed('/w/p')
    expect(names()).toContain('f050')
    expect(tree.scrollTop).toBe(53 * 28)
    expect(top()).toBe('/w/p/f050')

    await changed('/w/p')
    expect(names()).toContain('f050')
    expect(tree.scrollTop).toBe(53 * 28)
  })
})

describe('offline (V23, V26)', () => {
  const machineState = (state: string) => machineEvent('machine.state', { id: 'm1', state })

  it('keeps what it read, greyed, and reads it all again once back', async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('d'), file('k')], { parent: '/r' }))
    answer(LIST('/r/x/d', 0, 'm1'), page('/r/x/d', [file('in')], { parent: '/r/x' }))
    answer(LIST('~'), page('/home/u', [], { parent: '/home' }))
    answer(STAT, start('/home/u'))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await rowOf('/r/x/d').get('[data-test=tree-item]').trigger('click')
    await settle()
    const tree = () => wrapper.get('[data-test=tree]')
    ;(tree().element as HTMLElement).scrollTop = 40
    tree().element.dispatchEvent(new Event('scroll'))

    await machineState('offline')
    expect(byTest('panel-offline').text()).toBe('box is offline. This may be out of date.')
    expect(tree().element.contains(byTest('panel-offline').element)).toBe(false)
    expect(tree().attributes()).toHaveProperty('data-stale')
    expect(tree().classes()).toContain('opacity-60')
    expect(names()).toEqual(['d', 'in', 'k'])
    expect(rowOf('/r/x/k').get('[data-test=tree-item]').attributes()).toHaveProperty('disabled')
    expect(rowOf('/r/x/k').get('[data-test=tree-menu]').attributes()).toHaveProperty('disabled')
    expect(rowOf('/r/x/d').get('[data-test=tree-menu]').attributes()).toHaveProperty('disabled')
    expect((tree().element as HTMLElement).scrollTop).toBe(40)

    await machineState('connected')
    expect(byTest('panel-offline').exists()).toBe(false)
    expect(tree().attributes('data-stale')).toBe(undefined)
    expect(listed(LIST('/r/x', 0, 'm1'))).toBe(2)
    expect(listed(LIST('/r/x/d', 0, 'm1'))).toBe(2)
    expect(where()).toEqual({ machine: 'm1', root: '/r/x', expanded: ['/r/x/d'] })
    expect((tree().element as HTMLElement).scrollTop).toBe(40)

    // Another machine can be picked while one is offline.
    await machineState('offline')
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    await wrapper.findAll('[data-test=panel-machine] li[role=option]')[0]!.trigger('mousedown')
    await settle()
    expect(where()?.machine).toBe('local')
    expect(byTest('panel-offline').exists()).toBe(false)
  })

  it('offline since the page loaded: nothing read, then read once back', async () => {
    remote({ state: 'offline' })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('k')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    expect(byTest('panel-offline').text()).toBe('box is offline.')
    expect(listed(LIST('/r/x', 0, 'm1'))).toBe(0)
    await machineState('connected')
    expect(byTest('panel-offline').exists()).toBe(false)
    expect(listed(LIST('/r/x', 0, 'm1'))).toBe(1)
    expect(names()).toEqual(['k'])
  })
})
