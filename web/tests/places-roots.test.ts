// The folders made root (PRD-43 S6): what tells the machine's core of one and what does not, and
// the two groups of Places.
import { enableAutoUnmount, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TIMEOUT_MS } from '../src/api'
import FilePanel from '../src/components/files/FilePanel.vue'
import type { PanelLocation } from '../src/files/panel'
import { type Pane, panes } from '../src/files/panes'
import { resetPathLinks } from '../src/files/pathLinks'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import {
  answer,
  calls,
  error,
  intersectAll,
  later,
  type Reply,
  router,
  sessionOf,
  settle,
  useFakeCore,
  wrapper,
} from './harness'
import {
  byTest,
  dir,
  file,
  hello,
  itemOf,
  LIST,
  openMenu,
  openPanel,
  page,
  pick,
  remote,
  S1,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()
enableAutoUnmount(afterEach)

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  resetPathLinks()
})
afterEach(() => {
  vi.useRealTimers()
  panes.extra = []
  closeRightPanel()
})

const STAT = 'POST /api/files/stat'
const REMOTE_STAT = 'POST /api/machines/m1/api/files/stat'
const RECORD = 'POST /api/files/roots'
const REMOTE_RECORD = 'POST /api/machines/m1/api/files/roots'
const ROOTS = 'GET /api/files/roots'
const REMOTE_ROOTS = 'GET /api/machines/m1/api/files/roots'
const RECENT = 'GET /api/agents/A1/recent-folders'
const REMOTE_RECENT = 'GET /api/machines/m1/api/agents/A9/recent-folders'

const statOf = (path: string, kind: 'dir' | 'file' | 'missing') => ({
  status: 200,
  body: { items: [{ path, kind, mtime: 1 }] },
})
const at = (root: string, machine = 'local'): PanelLocation => ({ machine, root, expanded: [] })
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
const foldersOf = (...paths: string[]) => ({
  status: 200,
  body: { folders: paths.map((path) => ({ path })) },
})
/** The records sent, to any machine. */
const records = () =>
  calls.filter((c) => c.method === 'POST' && c.path.endsWith('/api/files/roots'))

/** S1's folder `/w/p` with `docs` in it, shown on this machine; machine m1 is there too. */
async function openLocal() {
  remote()
  answer(LIST('/w/p'), page('/w/p', [dir('docs'), file('a.txt')], { parent: '/w' }))
  answer(LIST('/w/p/docs'), page('/w/p/docs', [], { parent: '/w/p' }))
  await openPanel()
}

async function openRemote() {
  remote()
  answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('sub')], { parent: '/r' }))
  answer(LIST('/r/x/sub', 0, 'm1'), page('/r/x/sub', [], { parent: '/r/x' }))
  await openPanel('/m/m1/sessions/S9')
  await hello()
}

/** A second list, drawn beside the app. */
async function second(location: PanelLocation): Promise<{ pane: Pane; drawn: VueWrapper }> {
  panes.extra.push({ id: 'p1', location, scrollTop: 0, moves: 0 })
  const pane = panes.extra[0]!
  const drawn = mount(FilePanel, {
    props: { pane },
    global: { plugins: [router] },
    attachTo: document.body,
  })
  await settle()
  return { pane, drawn }
}

async function setAsRoot(path: string) {
  await openMenu(path)
  await pick('Set as root')
}

async function typePath(text: string) {
  const field = wrapper.get('[data-test=panel-path]')
  await field.setValue(text)
  await field.trigger('keydown', { key: 'Enter' })
  await settle()
}

async function press(test: string) {
  await wrapper.get(`[data-test=${test}]`).trigger('click')
  await settle()
}

function saysNothing() {
  expect(wrapper.find('[role=alert]').exists()).toBe(false)
  expect(byTest('unreachable').exists()).toBe(false)
  expect(byTest('file-notice').exists()).toBe(false)
  expect(byTest('toast').exists()).toBe(false)
}

describe('Set as root is recorded (V1)', () => {
  it('once, with the folder', async () => {
    await openLocal()
    await setAsRoot('/w/p/docs')
    expect(panes.main.location).toEqual(at('/w/p/docs'))
    expect(sent(RECORD)).toEqual([{ path: '/w/p/docs' }])
    expect(records()).toHaveLength(1)
  })

  it('on the machine the folder is on', async () => {
    await openRemote()
    await setAsRoot('/r/x/sub')
    expect(panes.main.location).toEqual(at('/r/x/sub', 'm1'))
    expect(sent(REMOTE_RECORD)).toEqual([{ path: '/r/x/sub' }])
    expect(records()).toHaveLength(1)
  })

  it('from another list too, which alone moves', async () => {
    await openLocal()
    const { pane, drawn } = await second(at('/w/p'))
    await drawn
      .get('[data-test=tree-row][data-path="/w/p/docs"] [data-test=tree-menu]')
      .trigger('click')
    await settle()
    await drawn.get('[data-test=row-menu] [data-action=set-root]').trigger('click')
    await settle()
    expect(pane.location).toEqual(at('/w/p/docs'))
    expect(panes.main.location).toEqual(at('/w/p'))
    expect(sent(RECORD)).toEqual([{ path: '/w/p/docs' }])
  })
})

describe('a path typed is recorded (V2)', () => {
  it('a folder, as the core spells it', async () => {
    await openLocal()
    answer(STAT, statOf('/home/u/q', 'dir'))
    answer(LIST('/home/u/q'), page('/home/u/q', []))
    await typePath('~/q/')
    expect(panes.main.location?.root).toBe('/home/u/q')
    expect(sent(RECORD)).toEqual([{ path: '/home/u/q' }])
  })

  it('a file: the folder it is in', async () => {
    await openLocal()
    answer(STAT, statOf('/w/p/docs/n.md', 'file'))
    answer('POST /api/files/link', { status: 200, body: { code: 'C1' } })
    answer('GET /api/files/content?path=%2Fw%2Fp%2Fdocs%2Fn.md&offset=0', 'pending')
    await typePath('/w/p/docs/n.md')
    expect(panes.main.location?.root).toBe('/w/p/docs')
    expect(sent(RECORD)).toEqual([{ path: '/w/p/docs' }])
  })

  it('a folder that came between the two questions', async () => {
    await openLocal()
    answer(STAT, statOf('/w/new', 'missing'))
    answer(LIST('/w/new'), page('/w/new', []))
    await typePath('/w/new')
    expect(panes.main.location?.root).toBe('/w/new')
    expect(sent(RECORD)).toEqual([{ path: '/w/new' }])
  })

  it('not one that is not there, nor one that is not a full path', async () => {
    await openLocal()
    answer(STAT, statOf('/nope', 'missing'))
    answer(LIST('/nope'), error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'))
    answer(LIST('rel'), error(400, 'DIR_NOT_ABSOLUTE', 'Enter a full path.'))
    await typePath('/nope')
    expect(byTest('panel-error').text()).toBe('That folder does not exist.')
    await typePath('rel')
    expect(byTest('panel-error').text()).toBe('Enter a full path.')
    expect(panes.main.location?.root).toBe('/w/p')
    expect(records()).toEqual([])
  })
})

describe('what is not recorded (V3)', () => {
  it('opening a folder, up one level, and another conversation', async () => {
    signedIn([S1, sessionOf('S2', { cwd: '/w/other' })])
    answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
    answer(LIST('/w/p/docs'), page('/w/p/docs', []))
    answer(LIST('/w'), page('/w', [dir('p')]))
    answer(LIST('/w/other'), page('/w/other', []))
    await openPanel()
    await itemOf('/w/p/docs').trigger('click')
    await settle()
    expect(panes.main.location?.expanded).toEqual(['/w/p/docs'])
    await press('panel-up')
    expect(panes.main.location?.root).toBe('/w')
    await router.push('/sessions/S2')
    await settle()
    expect(panes.main.location?.root).toBe('/w/other')
    expect(records()).toEqual([])
  })

  it('a drive', async () => {
    answer('GET /api/hub', {
      status: 200,
      body: { api: 1, version: '0.8.0', pid: 1, os: 'windows' },
    })
    signedIn([sessionOf('S1', { cwd: 'C:\\w' })])
    const drives = (path: string, parent: string | null) => {
      const p = page(path, [], { parent })
      return { ...p, body: { ...p.body, roots: ['C:\\', 'D:\\'] } }
    }
    answer(LIST('C:\\w'), drives('C:\\w', 'C:\\'))
    answer(LIST('D:\\'), drives('D:\\', null))
    await openPanel()
    await wrapper.findAll('[data-test=panel-drive]')[1]!.trigger('click')
    await settle()
    expect(panes.main.location?.root).toBe('D:\\')
    expect(records()).toEqual([])
  })

  it('another machine', async () => {
    await openLocal()
    await hello()
    answer(LIST('~', 0, 'm1'), page('/home/r', []))
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    await wrapper.findAll('[data-test=panel-machine] li[role=option]')[1]!.trigger('mousedown')
    await settle()
    expect(panes.main.location).toEqual(at('/home/r', 'm1'))
    expect(records()).toEqual([])
  })

  it('any row of Places', async () => {
    await openLocal()
    answer(STAT, statOf('/home/u', 'dir'))
    answer(LIST('/home/u'), page('/home/u', []))
    answer(LIST('/w/a'), page('/w/a', []))
    answer('GET /api/files/trash', 'pending')
    answer(LIST('/w/mine'), page('/w/mine', []))
    answer(RECENT, foldersOf('/w/a'))
    answer(ROOTS, foldersOf('/w/mine'))
    answer('GET /api/agents', { status: 200, body: { agents: [agent('A1')] } })
    wrapper.unmount()
    await openPanel()
    for (const [row, root] of [
      ['place-home', '/home/u'],
      ['place-root', '/w/mine'],
      ['place-recent', '/w/a'],
      ['place-trash', '/w/a'],
    ] as const) {
      await press('panel-places')
      await press(row)
      expect(panes.main.location?.root).toBe(root)
    }
    expect(byTest('trash').exists()).toBe(true)
    expect(records()).toEqual([])
  })

  it('a folder link in a conversation', async () => {
    signedIn()
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: {
        items: [
          { type: 'user', text: 'where?' },
          { type: 'assistant', text: 'In `docs/`.' },
        ],
        unavailable: false,
        session: S1,
        pending: [],
        queued: [],
        turnRunning: false,
        seq: 0,
        model: null,
        mode: null,
        models: [],
        modes: [],
      },
    })
    answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
    answer(LIST('/w/p/docs'), page('/w/p/docs', []))
    await openPanel()
    answer(STAT, statOf('/w/p/docs', 'dir'))
    intersectAll()
    await settle()
    await wrapper.get('[data-test=path-link]').trigger('click')
    await settle()
    expect(panes.main.location?.root).toBe('/w/p/docs')
    expect(records()).toEqual([])
  })
})

describe('a record that fails (V4)', () => {
  const failures: [string, Reply][] = [
    ['500', { status: 500 }],
    ['404', error(404, 'NOT_FOUND', 'No such route.')],
    ['no connection', 'network-error'],
  ]
  for (const [name, reply] of failures) {
    it(`${name}: the root changes all the same, nothing is said, nothing is sent again`, async () => {
      await openLocal()
      answer(RECORD, reply)
      await setAsRoot('/w/p/docs')
      expect(panes.main.location?.root).toBe('/w/p/docs')
      saysNothing()
      expect(records()).toHaveLength(1)
    })

    it(`${name} from another machine: the same`, async () => {
      await openRemote()
      answer(REMOTE_RECORD, reply)
      answer(REMOTE_STAT, statOf('/r/x/sub', 'dir'))
      await typePath('/r/x/sub')
      expect(panes.main.location?.root).toBe('/r/x/sub')
      saysNothing()
      expect(records()).toHaveLength(1)
    })
  }

  it('no answer in time: the same', async () => {
    await openLocal()
    answer(RECORD, 'pending')
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await setAsRoot('/w/p/docs')
    expect(panes.main.location?.root).toBe('/w/p/docs')
    await vi.advanceTimersByTimeAsync(TIMEOUT_MS)
    await settle()
    saysNothing()
    expect(records()).toHaveLength(1)
  })
})

describe('the two groups of Places', () => {
  /** This machine with agent A1 and m1 with A9, both lists as they are answered. */
  async function openWithAgents() {
    remote()
    answer('GET /api/agents', { status: 200, body: { agents: [agent('A1')] } })
    answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [agent('A9')] } })
    answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
    answer(LIST('/w/p/docs'), page('/w/p/docs', []))
    await openPanel()
    await hello()
    answer(STAT, statOf('/home/u', 'dir'))
  }
  const openPlaces = () => press('panel-places')
  const menu = () => wrapper.get('[data-test=places-menu]')
  const tips = (test: string) =>
    menu()
      .findAll(`[data-test=${test}]`)
      .map((i) => i.attributes('data-tip'))
  /** Every row and title of the menu, top to bottom. */
  const lines = () =>
    menu()
      .findAll('button, [data-test=places-title], [data-test=places-loading]')
      .map((e) =>
        e.element.tagName === 'BUTTON' && e.find('[data-test=place-name]').exists()
          ? `${e.get('[data-test=place-name]').text()} in ${e.get('[data-test=place-parent]').text()}`
          : e.text(),
      )

  it('come under their titles, between Home and Recently deleted (V5)', async () => {
    await openWithAgents()
    answer(ROOTS, foldersOf('/z/reports', '/w/both', '/a/project'))
    answer(RECENT, foldersOf('/w/both', '/w/used'))
    await openPlaces()
    expect(lines()).toEqual([
      'Home/home/u',
      'Your folders',
      'reports in /z',
      'both in /w',
      'project in /a',
      'Agent folders',
      'both in /w',
      'used in /w',
      'Recently deleted',
    ])
    expect(tips('place-root')).toEqual(['/z/reports', '/w/both', '/a/project'])
    expect(tips('place-recent')).toEqual(['/w/both', '/w/used'])
    const lists = menu().findAll('[role=list]')
    expect(
      lists.map((l) => document.getElementById(l.attributes('aria-labelledby')!)?.textContent?.trim()),
    ).toEqual(['Your folders', 'Agent folders'])
  })

  it('ten folders made root take no place from the agents’ (V5)', async () => {
    await openWithAgents()
    const ten = (name: string) => Array.from({ length: 10 }, (_, i) => `/w/${name}${i}`)
    answer(ROOTS, foldersOf(...ten('mine')))
    answer(RECENT, foldersOf(...ten('used')))
    await openPlaces()
    expect(tips('place-root')).toEqual(ten('mine'))
    expect(tips('place-recent')).toEqual(ten('used'))
  })

  const nothing: [string, Reply][] = [
    ['empty', foldersOf()],
    ['answering 500', { status: 500 }],
    ['not known to an older Hub', error(404, 'NOT_FOUND', 'No such route.')],
    ['out of reach', 'network-error'],
  ]
  for (const [name, reply] of nothing) {
    it(`one ${name} is left out with its title, saying nothing (V6)`, async () => {
      await openWithAgents()
      answer(ROOTS, reply)
      answer(RECENT, foldersOf('/w/used'))
      await openPlaces()
      expect(lines()).toEqual(['Home/home/u', 'Agent folders', 'used in /w', 'Recently deleted'])
      saysNothing()
      await openPlaces()

      answer(ROOTS, foldersOf('/w/mine'))
      answer(RECENT, reply)
      await openPlaces()
      expect(lines()).toEqual(['Home/home/u', 'Your folders', 'mine in /w', 'Recently deleted'])
      saysNothing()
      await openPlaces()

      answer(ROOTS, reply)
      await openPlaces()
      expect(lines()).toEqual(['Home/home/u', 'Recently deleted'])
      saysNothing()
    })
  }

  it('one that does not answer in time is left out too (V6)', async () => {
    await openWithAgents()
    answer(ROOTS, 'pending')
    answer(RECENT, foldersOf('/w/used'))
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await openPlaces()
    await vi.advanceTimersByTimeAsync(TIMEOUT_MS)
    await settle()
    expect(lines()).toEqual(['Home/home/u', 'Agent folders', 'used in /w', 'Recently deleted'])
    saysNothing()
  })

  for (const [name, slowKey, readyKey] of [
    ['the folders made root', ROOTS, RECENT],
    ['the agents’ folders', RECENT, ROOTS],
  ] as const) {
    it(`while ${name} are still to come, only Loading… (V7)`, async () => {
      await openWithAgents()
      const slow = later()
      answer(slowKey, slow.reply)
      answer(readyKey, foldersOf('/w/ready'))
      await openPlaces()
      expect(lines()).toEqual(['Home', 'Loading…', 'Recently deleted'])
      slow.give(foldersOf('/w/slow'))
      await settle()
      expect(byTest('places-loading').exists()).toBe(false)
      expect(tips('place-root')).toHaveLength(1)
      expect(tips('place-recent')).toHaveLength(1)
    })
  }

  it('picking one makes it the root of that list, every folder closed (V8)', async () => {
    await openWithAgents()
    await itemOf('/w/p/docs').trigger('click')
    await settle()
    expect(panes.main.location?.expanded).toEqual(['/w/p/docs'])
    const { pane } = await second(at('/w/p'))
    answer(ROOTS, foldersOf('/w'))
    answer(LIST('/w'), page('/w', [dir('p')]))
    await openPlaces()
    await press('place-root')
    expect(panes.main.location).toEqual(at('/w'))
    expect(pane.location).toEqual(at('/w/p'))
  })

  it('one that is gone says why, as any root does (V8)', async () => {
    await openWithAgents()
    answer(ROOTS, foldersOf('/w/gone'))
    answer(LIST('/w/gone'), error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'))
    await openPlaces()
    await press('place-root')
    expect(panes.main.location).toEqual(at('/w/gone'))
    expect(byTest('panel-error').text()).toContain('That folder does not exist.')
  })

  it('opened before the record is answered, waits for it to read the list (V9)', async () => {
    await openWithAgents()
    const record = later()
    answer(RECORD, record.reply)
    answer(ROOTS, foldersOf('/w/old'))
    await setAsRoot('/w/p/docs')
    await openPlaces()
    const asked = () => calls.filter((c) => `${c.method} ${c.path}` === ROOTS).length
    expect(asked()).toBe(0)
    expect(byTest('places-loading').exists()).toBe(true)

    answer(ROOTS, foldersOf('/w/p/docs', '/w/old'))
    record.give({ status: 204 })
    await settle()
    expect(asked()).toBe(1)
    expect(tips('place-root')).toEqual(['/w/p/docs', '/w/old'])
  })

  it('an answer for the machine shown before is dropped (V10)', async () => {
    await openWithAgents()
    const slow = later()
    answer(ROOTS, slow.reply)
    answer(RECENT, foldersOf('/w/used'))
    await openPlaces()
    await openPlaces()

    answer(LIST('~', 0, 'm1'), page('/home/r', []))
    answer(REMOTE_STAT, statOf('/home/r', 'dir'))
    answer(REMOTE_ROOTS, foldersOf('/r/mine'))
    answer(REMOTE_RECENT, foldersOf('/r/used'))
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    await wrapper.findAll('[data-test=panel-machine] li[role=option]')[1]!.trigger('mousedown')
    await settle()
    await openPlaces()
    const remoteLines = [
      'Home/home/r',
      'Your folders',
      'mine in /r',
      'Agent folders',
      'used in /r',
      'Recently deleted',
    ]
    expect(lines()).toEqual(remoteLines)
    slow.give(foldersOf('/w/mine'))
    await settle()
    expect(lines()).toEqual(remoteLines)
  })
})
