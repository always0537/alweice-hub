// Where the files panel is (PRD-37 C5): each conversation's place, kept per window and for a new
// window, the first place of a conversation, file tabs, signing out and locking, and I11.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { openFolderLink } from '../src/files/extraPanes'
import {
  PANEL_KEY,
  PANEL_LAST_KEY,
  PANEL_MAX,
  type PanelLocation,
} from '../src/files/panel'
import { goUp, panelState, panes, reveal, setRoot, toggleExpanded } from '../src/files/panes'
import { pathKey } from '../src/files/path'
import { resetTree, treeState } from '../src/files/tree'
import { lockNow, lockState } from '../src/lock'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { ui } from '../src/ui'
import {
  closeRightPanel,
  openRightPanel,
  resetRightPanel,
  rightPanel,
} from '../src/workspace/layout'
import { activeTab, openFile, TABS_KEY, type Tab } from '../src/workspace/tabs'
import {
  answer,
  fakeFetch,
  lastSocket,
  later,
  load,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const setWidth = (value: number) =>
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })

/**
 * Any folder the panel reads is there and empty, any file a tab shows is `x`, and every stat says
 * each path is unchanged: this file is about where the panel is, not what it shows.
 */
function anyFolder(path: string, init: RequestInit = {}): Promise<Response> {
  const json = (body: unknown) =>
    Promise.resolve(new Response(JSON.stringify(body), { status: 200 }))
  const home = (p: string) => (p === '~' ? '/home/u' : p.replace(/^~\//, '/home/u/'))
  const list = /^(?:\/api\/machines\/[^/]+\/api)?\/api\/files\/list\?path=([^&]*)&offset=0$/.exec(
    path,
  )
  if (list) {
    return json({
      path: home(decodeURIComponent(list[1]!)),
      parent: null,
      roots: ['/'],
      total: 0,
      offset: 0,
      entries: [],
      mtime: 1,
    })
  }
  // A file's tab reads its first piece (PRD37-S7).
  if (/\/api\/files\/content\?/.test(path)) {
    return Promise.resolve(
      new Response('x', {
        status: 200,
        headers: { 'X-File-Size': '1', 'X-File-Mtime': '1', 'X-File-Kind': 'text' },
      }),
    )
  }
  if (/\/api\/files\/watch$/.test(path)) {
    return json({ lease: 'L1', watching: [], fallback: [] })
  }
  if (/\/api\/files\/stat$/.test(path)) {
    const { paths } = JSON.parse(String(init.body)) as { paths: string[] }
    return json({
      items: paths.map((p) =>
        /\.md$/.test(p)
          ? { path: home(p), kind: 'file', size: 1, mtime: 1 }
          : { path: home(p), kind: 'dir', mtime: 1 },
      ),
    })
  }
  return fakeFetch(path, init)
}

beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(anyFolder))
  resetRightPanel()
  resetTree()
})
afterEach(() => {
  setWidth(1024)
  closeRightPanel()
})

const S1 = sessionOf('S1', { cwd: '/w/p' })
const S2 = sessionOf('S2', { cwd: '/w/q' })
const S3 = sessionOf('S3', { cwd: '/w/r' })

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
  remoteVersion: '0.9.0',
  remoteApi: 1,
  features: ['files'],
}

function signedInWith(sessions: Session[], machines: MachineView[] = []) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
}

/** The page loaded again: the storage stays, what the page knew goes. */
async function reload(path: string, sessions: Session[], machines: MachineView[] = []) {
  wrapper.unmount()
  resetSession()
  resetSessions()
  signedInWith(sessions, machines)
  await open(path)
}

const loc = (root: string, expanded: string[] = [], machine = 'local'): PanelLocation => ({
  machine,
  root,
  expanded,
})
const where = () => panes.main.location
const saved = (storage: Storage, key: string) =>
  JSON.parse(storage.getItem(key) ?? 'null') as Record<string, PanelLocation> | null
const keep = (storage: Storage, key: string, map: unknown) =>
  storage.setItem(key, typeof map === 'string' ? map : JSON.stringify(map))

async function go(path: string) {
  await router.push(path)
  await settle()
}

describe('the first place of a conversation (V1)', () => {
  it("a conversation of this computer starts at its working folder, none at the home folder", async () => {
    signedInWith([S1, S2])
    await open('/sessions/S1')
    expect(panelState.owner).toBe('local/S1')
    expect(where()).toEqual(loc('/w/p'))

    wrapper.unmount()
    resetSession()
    resetSessions()
    sessionStorage.clear()
    localStorage.clear()
    signedInWith([S1])
    await open('/')
    expect(panelState.owner).toBe(null)
    expect(where()).toEqual(loc('~'))
  })

  it("another machine's conversation starts there", async () => {
    const S9 = sessionOf('S9', { cwd: '/r/x' })
    signedInWith([], [m1])
    answer('GET /api/machines/m1/api/sessions', {
      status: 200,
      body: { sessions: [S9], seq: 0, run: 'Ra' },
    })
    answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/machines/m1/api/sessions/S9/items', 'pending')
    await open('/m/m1/sessions/S9')
    lastSocket().serverOpen()
    await settle()
    expect(panelState.owner).toBe('m1/S9')
    expect(where()).toEqual(loc('/r/x', [], 'm1'))
  })

  it('waits for the list, and a conversation not on it starts at home', async () => {
    const list = later()
    signedInWith([S1])
    answer('GET /api/sessions', list.reply)
    await open('/sessions/S1')
    expect(panelState.owner).toBe('local/S1')
    expect(where()).toBe(null)
    list.give({ status: 200, body: { sessions: [S1], seq: 0, run: 'R' } })
    await settle()
    expect(where()).toEqual(loc('/w/p'))

    await reload('/sessions/SX', [S1])
    expect(where()).toEqual(loc('~'))
  })

  it('waits for the list also when the page loads at the conversation', async () => {
    const list = later()
    signedInWith([S1])
    answer('GET /api/sessions', list.reply)
    await load('/sessions/S1')
    expect(panelState.owner).toBe('local/S1')
    list.give({ status: 200, body: { sessions: [S1], seq: 0, run: 'R' } })
    await settle()
    expect(where()).toEqual(loc('/w/p'))
  })
})

describe('each conversation keeps its place (V2)', () => {
  it('moving between conversations, closing the panel and loading the page again', async () => {
    signedInWith([S1, S2])
    await open('/sessions/S1')
    setRoot(panes.main, '/w/p/src')
    toggleExpanded(panes.main, '/w/p/src/a')
    await go('/sessions/S2')
    expect(panelState.owner).toBe('local/S2')
    expect(where()).toEqual(loc('/w/q'))
    await go('/sessions/S1')
    expect(where()).toEqual(loc('/w/p/src', ['/w/p/src/a']))

    openRightPanel()
    await settle()
    closeRightPanel()
    await settle()
    openRightPanel()
    await settle()
    expect(where()).toEqual(loc('/w/p/src', ['/w/p/src/a']))

    await reload('/sessions/S1', [S1, S2])
    expect(where()).toEqual(loc('/w/p/src', ['/w/p/src/a']))
  })

  it('closing a folder closes every folder open inside it', async () => {
    signedInWith([S1])
    await open('/sessions/S1')
    toggleExpanded(panes.main, '/w/p/a')
    toggleExpanded(panes.main, '/w/p/a/b')
    toggleExpanded(panes.main, '/w/p/c')
    toggleExpanded(panes.main, '/w/p/a')
    expect(where()!.expanded).toEqual(['/w/p/c'])
  })
})

describe('a file tab (V3, V7)', () => {
  it('leaves the panel where it is and marks the file; a conversation tab clears the mark', async () => {
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    signedInWith([S1])
    await open('/sessions/S1')
    setRoot(panes.main, '/w/p/src')
    openFile('local', '/w/p/a.md')
    await settle()
    expect(activeTab.value?.kind).toBe('file')
    expect(panelState.owner).toBe('local/S1')
    expect(where()).toEqual(loc('/w/p/src'))
    expect(panelState.revealed).toEqual({ machine: 'local', path: '/w/p/a.md' })

    await go('/sessions/S1')
    expect(panelState.revealed).toBe(null)
    reveal('local', '/w/p/b.md')
    expect(panelState.revealed).toEqual({ machine: 'local', path: '/w/p/b.md' })
    // Nothing else moves.
    expect(where()).toEqual(loc('/w/p/src'))
  })

  it('loaded again on a file tab, the panel takes the nearest conversation tab, the left one first', async () => {
    const tabs: Tab[] = [
      { kind: 'session', machine: 'local', id: 'S1' },
      { kind: 'file', machine: 'local', path: '/w/p/a.md' },
      { kind: 'session', machine: 'local', id: 'S2' },
    ]
    sessionStorage.setItem(TABS_KEY, JSON.stringify({ tabs, active: null }))
    keep(sessionStorage, PANEL_KEY, {
      'local/S1': loc('/w/p/one'),
      'local/S2': loc('/w/q/two'),
    })
    answer('POST /api/files/link/resolve', {
      status: 200,
      body: { machine: 'local', path: '/w/p/a.md' },
    })
    signedInWith([S1, S2])
    await open('/files/c1')
    expect(activeTab.value?.kind).toBe('file')
    expect(panelState.owner).toBe('local/S1')
    expect(where()).toEqual(loc('/w/p/one'))
    expect(panelState.revealed).toEqual({ machine: 'local', path: '/w/p/a.md' })
  })

  it('with no conversation tab, at the home folder, kept nowhere', async () => {
    const tabs: Tab[] = [{ kind: 'file', machine: 'local', path: '/w/p/a.md' }]
    sessionStorage.setItem(TABS_KEY, JSON.stringify({ tabs, active: null }))
    answer('POST /api/files/link/resolve', {
      status: 200,
      body: { machine: 'local', path: '/w/p/a.md' },
    })
    signedInWith([S1])
    await open('/files/c1')
    expect(activeTab.value?.kind).toBe('file')
    expect(panelState.owner).toBe(null)
    expect(where()).toEqual(loc('~'))
    setRoot(panes.main, '/w')
    expect(sessionStorage.getItem(PANEL_KEY)).toBe(null)
  })
})

describe('what is kept (V4)', () => {
  it('every change goes to both storages', async () => {
    signedInWith([S1])
    await open('/sessions/S1')
    const first = { 'local/S1': loc('/w/p') }
    expect(saved(sessionStorage, PANEL_KEY)).toEqual(first)
    expect(saved(localStorage, PANEL_LAST_KEY)).toEqual(first)
    toggleExpanded(panes.main, '/w/p/a')
    const now = { 'local/S1': loc('/w/p', ['/w/p/a']) }
    expect(saved(sessionStorage, PANEL_KEY)).toEqual(now)
    expect(saved(localStorage, PANEL_LAST_KEY)).toEqual(now)
  })

  it('a new window starts from localStorage; a window with its own keeps its own', async () => {
    keep(localStorage, PANEL_LAST_KEY, { 'local/S1': loc('/w/z') })
    signedInWith([S1])
    await open('/sessions/S1')
    expect(where()).toEqual(loc('/w/z'))

    keep(sessionStorage, PANEL_KEY, { 'local/S1': loc('/w/own') })
    keep(localStorage, PANEL_LAST_KEY, { 'local/S1': loc('/w/other') })
    await reload('/sessions/S1', [S1])
    expect(where()).toEqual(loc('/w/own'))
  })

  it(`keeps at most ${PANEL_MAX}, dropping the one used longest ago`, async () => {
    const many: Record<string, PanelLocation> = { 'local/S1': loc('/w/p/kept') }
    for (let i = 1; i < PANEL_MAX; i++) many[`local/X${i}`] = loc(`/x/${i}`)
    keep(sessionStorage, PANEL_KEY, many)
    signedInWith([S1, S2])
    await open('/sessions/S1')
    // Just read: now the one used last.
    expect(Object.keys(saved(sessionStorage, PANEL_KEY)!).at(-1)).toBe('local/S1')
    await go('/sessions/S2')
    const keys = Object.keys(saved(sessionStorage, PANEL_KEY)!)
    expect(keys).toHaveLength(PANEL_MAX)
    expect(keys).not.toContain('local/X1')
    expect(keys).toContain('local/S1')
    expect(keys.at(-1)).toBe('local/S2')
  })

  it('skips what cannot be read', async () => {
    keep(sessionStorage, PANEL_KEY, 'not json')
    signedInWith([S1, S2, S3])
    await open('/sessions/S1')
    expect(where()).toEqual(loc('/w/p'))

    keep(sessionStorage, PANEL_KEY, {
      'local/S1': { machine: 'local', root: 5, expanded: [] },
      'local/S2': { machine: 'local', root: '/ok', expanded: ['/ok/a'] },
      'local/S3': { machine: 'local', root: '/ok', expanded: [1] },
    })
    await reload('/sessions/S1', [S1, S2, S3])
    expect(where()).toEqual(loc('/w/p'))
    await go('/sessions/S2')
    expect(where()).toEqual(loc('/ok', ['/ok/a']))
    await go('/sessions/S3')
    expect(where()).toEqual(loc('/w/r'))
  })
})

describe('signing out (V5)', () => {
  it('forgets every place, kept and in memory', async () => {
    answer('POST /api/auth/logout', { status: 204 })
    signedInWith([S1])
    await open('/sessions/S1')
    setRoot(panes.main, '/w/p/src')
    await wrapper.get('[data-test=sign-out]').trigger('click')
    await settle()
    expect(sessionStorage.getItem(PANEL_KEY)).toBe(null)
    expect(localStorage.getItem(PANEL_LAST_KEY)).toBe(null)
    expect(panelState.owner).toBe(null)
    expect(where()).toBe(null)

    answer('POST /api/auth/login', { status: 204 })
    answer('GET /api/auth/state', state(true, true))
    await wrapper.get('input[type=password]').setValue('pw')
    await wrapper.get('form').trigger('submit')
    await settle()
    openRightPanel()
    await settle()
    expect(where()?.machine).toBe('local')
    expect(where()?.expanded).toEqual([])
    expect(panelState.owner).toBe(null)
  })

  it('a 401 does the same', async () => {
    answer('POST /api/auth/logout', {
      status: 401,
      body: { error: { code: 'UNAUTHORIZED', message: 'Sign in first.' } },
    })
    signedInWith([S1])
    await open('/sessions/S1')
    setRoot(panes.main, '/w/p/src')
    await wrapper.get('[data-test=sign-out]').trigger('click')
    await settle()
    expect(sessionStorage.getItem(PANEL_KEY)).toBe(null)
    expect(localStorage.getItem(PANEL_LAST_KEY)).toBe(null)
    expect(where()).toBe(null)
  })
})

describe('openFolderLink (V6)', () => {
  it('opens the panel with a list there; the main one, and what is kept of it, stay', async () => {
    signedInWith([S1], [m1])
    await open('/sessions/S1')
    toggleExpanded(panes.main, '/w/docs/a')
    const main = where()
    const kept = saved(sessionStorage, PANEL_KEY)
    expect(rightPanel.open).toBe(false)
    openFolderLink('local', '/w/docs')
    expect(rightPanel.open).toBe(true)
    openFolderLink('m1', '/r')
    expect(panes.extra.map((p) => p.location)).toEqual([loc('/w/docs'), loc('/r', [], 'm1')])
    expect(where()).toEqual(main)
    expect(saved(sessionStorage, PANEL_KEY)).toEqual(kept)
  })

  it('opens the drawer on a narrow screen', async () => {
    signedInWith([S1])
    await open('/sessions/S1')
    const main = where()
    setWidth(375)
    openFolderLink('local', '/w/docs')
    expect(ui.rightDrawer).toBe(true)
    expect(panes.extra.map((p) => p.location)).toEqual([loc('/w/docs')])
    expect(where()).toEqual(main)
  })
})

describe('locking (V25)', () => {
  it('forgets the folders read and keeps the place', async () => {
    answer('POST /api/unlock', { status: 204 })
    signedInWith([S1])
    await open('/sessions/S1')
    setRoot(panes.main, '/w/p/src')
    toggleExpanded(panes.main, '/w/p/src/a')
    openRightPanel()
    await settle()
    const root = pathKey('local', '/w/p/src')
    expect(treeState.folders.get(root)?.status).toBe('ready')
    lockNow()
    await settle()
    expect(lockState.locked).toBe(true)
    expect(treeState.folders.size).toBe(0)
    await wrapper.get('[data-test=lock-password]').setValue('pw')
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    await settle()
    expect(lockState.locked).toBe(false)
    expect(where()).toEqual(loc('/w/p/src', ['/w/p/src/a']))
    expect(treeState.folders.get(root)?.status).toBe('ready')
  })
})

describe('the root and the folders open (V30)', () => {
  it('on Linux, `/` already ends with the separator', async () => {
    answer('GET /api/hub', { status: 200, body: { api: 1, version: '0.8.0', pid: 1, os: 'linux' } })
    keep(sessionStorage, PANEL_KEY, { 'local/S1': loc('/w/p', ['/a', '/a/b', '/w']) })
    signedInWith([S1])
    await open('/sessions/S1')
    goUp(panes.main, '/')
    expect(where()).toEqual(loc('/', ['/a', '/a/b', '/w', '/w/p']))
    toggleExpanded(panes.main, '/wx')
    toggleExpanded(panes.main, '/w/a')
    setRoot(panes.main, '/w')
    expect(where()!.expanded).toEqual(['/w/p', '/w/a'])
  })

  it('on Windows, a drive root and the case', async () => {
    answer('GET /api/hub', {
      status: 200,
      body: { api: 1, version: '0.8.0', pid: 1, os: 'windows' },
    })
    keep(sessionStorage, PANEL_KEY, { 'local/S1': loc('C:\\w', ['C:\\a', 'D:\\x']) })
    signedInWith([S1])
    await open('/sessions/S1')
    goUp(panes.main, 'C:\\')
    expect(where()).toEqual(loc('C:\\', ['C:\\a', 'C:\\w']))
    toggleExpanded(panes.main, 'c:/A/b')
    setRoot(panes.main, 'C:\\a')
    expect(where()!.expanded).toEqual(['c:/A/b'])
  })

  it('with the OS not known, both separators', async () => {
    keep(sessionStorage, PANEL_KEY, { 'local/S1': loc('/', ['/w\\a', '/wx', '/w/b']) })
    signedInWith([S1])
    await open('/sessions/S1')
    setRoot(panes.main, '/w')
    expect(where()!.expanded).toEqual(['/w\\a', '/w/b'])
  })
})
