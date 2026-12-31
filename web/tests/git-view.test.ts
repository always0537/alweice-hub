import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Session, SessionFolder } from '../src/api'
import type { ChangedFile, Changes } from '../src/git'
import { pinMain, unpinMain } from '../src/files/pin'
import { machinesState } from '../src/machines'
import { resetSession, session } from '../src/session'
import { resetSessions } from '../src/sessions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { showRight } from '../src/workspace/rightView'
import { activeTab, openDiff, openFile, openSession, setElsewhere } from '../src/workspace/tabs'
import { useAnyCore } from './any-core'
import { box } from './file-tab-helpers'
import {
  answer,
  calls,
  error,
  later,
  open,
  type Reply,
  sessionOf,
  setTouchPrimary,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()
useAnyCore()

const folder = (over: Partial<SessionFolder> = {}): SessionFolder => ({
  key: '/w',
  kind: 'main',
  repo: { key: '/w', name: 'w', root: '/w' },
  subpath: null,
  branch: 'fix/login',
  head: '5842fd2',
  gitError: null,
  missing: false,
  ...over,
})
const inGit = (id: string, cwd: string, over: Partial<SessionFolder> = {}): Session =>
  sessionOf(id, { cwd, folder: folder({ key: cwd, ...over }) })

const changed = (path: string, over: Partial<ChangedFile> = {}): ChangedFile => ({
  path,
  from: null,
  status: 'modified',
  added: 8,
  removed: 3,
  ...over,
})
const changes = (over: Partial<Changes> = {}): Changes => ({
  root: '/w/app',
  branch: 'fix/login',
  head: '5842fd2',
  target: 'master',
  ahead: 2,
  behind: 3,
  fetchProblem: null,
  uncommitted: { files: [changed('src/login.ts')], more: 0 },
  committed: { files: [], more: 0 },
  ...over,
})
const given = (over: Partial<Changes> = {}): Reply => ({ status: 200, body: changes(over) })
const ask = (cwd: string, m = 'local') =>
  `GET ${m === 'local' ? '' : `/api/machines/${m}`}/api/git/changes?folder=${encodeURIComponent(cwd)}`
const reads = () => calls.map((c) => `${c.method} ${c.path}`).filter((c) => c.includes('/api/git/changes'))

function served(list: Session[], machine: Partial<MachineView> = {}, there: Session[] = []) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions: list, seq: 0, run: 'R' } })
  for (const s of list) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  const machines = [box({ features: ['files', 'git-changes'], ...machine })]
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  answer('GET /api/machines/m1/api/sessions', { status: 200, body: { sessions: there, seq: 0, run: 'A' } })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  for (const s of there) answer(`GET /api/machines/m1/api/sessions/${s.id}/items`, 'pending')
}

const fetched = () => {
  const last = calls.filter((c) => c.path === '/api/git/fetch').at(-1)
  return (JSON.parse(last!.body!) as { folder: string }).folder
}

const APP = '/w/app'
async function showing(...replies: Reply[]) {
  served([
    inGit('S1', APP),
    inGit('S2', '/w/two'),
    inGit('S3', '/w/plain', { kind: 'plain' }),
    inGit('S4', '/w/three'),
  ])
  answer(ask(APP), ...replies)
  await open('/sessions/S1')
  showRight('git')
  await settle()
}

const find = (test: string) => wrapper.find(`[data-test=${test}]`)
const text = (test: string) => (find(test).exists() ? find(test).text() : null)
const group = (name: string) => wrapper.find(`[data-test=git-group][data-group=${name}]`)
const files = () => wrapper.findAll('[data-test=git-file]')
const paths = () => files().map((f) => f.attributes('data-path'))
const fileAt = (path: string) => wrapper.get(`[data-test=git-file][data-path="${path}"]`)

async function pass(ms: number) {
  await vi.advanceTimersByTimeAsync(ms)
  await settle()
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] })
  Object.defineProperty(window, 'innerWidth', { value: 1600, configurable: true })
  resetRightPanel()
})
afterEach(() => {
  setElsewhere(null)
  closeRightPanel()
  wrapper.unmount()
  vi.restoreAllMocks()
  vi.useRealTimers()
  Object.defineProperty(window, 'innerWidth', { value: 1024, configurable: true })
})

const EVERY_STATUS = [
  changed('src/login.ts'),
  changed('src/new.ts', { status: 'added', added: 5, removed: 0 }),
  changed('src/old.ts', { status: 'deleted', added: 0, removed: 9 }),
  changed('src/to.ts', { status: 'renamed', from: 'src/from.ts', added: 1, removed: 1 }),
]

describe('the git changes of a conversation', () => {
  it('what changed', async () => {
    await showing(
      given({
        uncommitted: { files: EVERY_STATUS, more: 0 },
        committed: { files: [changed('README.md')], more: 0 },
      }),
    )
    expect(text('git-branch')).toBe('fix/login')
    expect(find('git-branch').attributes('data-tip')).toBe('fix/login')
    expect(text('git-ahead')).toBe('To push 2')
    expect(text('git-behind')).toBe('To pull 3')
    expect(find('git-remote-problem').exists()).toBe(false)
    expect(group('uncommitted').get('[data-test=git-group-title]').text()).toBe('4')
    expect(group('committed').get('[data-test=git-group-title]').text()).toBe('1')

    const rows = group('uncommitted').findAll('[data-test=git-file]')
    const looks = rows.map((r) => [
      r.get('[data-test=git-status]').attributes('aria-label'),
      r.get('[data-test=git-file-name]').text(),
      r.get('[data-test=git-file-stat]').text(),
      r.attributes('data-tip'),
    ])
    expect(looks).toEqual([
      ['Modified', 'login.ts', '+8−3', '/w/app/src/login.ts'],
      ['Added', 'new.ts', '+5', '/w/app/src/new.ts'],
      ['Deleted', 'old.ts', '−9', '/w/app/src/old.ts'],
      ['Renamed', 'to.ts', '+1−1', '/w/app/src/to.ts from src/from.ts'],
    ])
    expect(rows[3]!.attributes('aria-label')).toBe(
      'Renamed from src/from.ts, /w/app/src/to.ts, 1 lines added, 1 removed',
    )
    expect(find('git-message').exists()).toBe(false)
  })

  it('shows names as text only', async () => {
    const name = '<b>x</b>.ts'
    await showing(given({ branch: '<i>b</i>', uncommitted: { files: [changed(name)], more: 0 } }))
    expect(text('git-branch')).toBe('<i>b</i>')
    expect(find('git-view').find('b, i').exists()).toBe(false)
  })

  it('what is left out', async () => {
    await showing(
      given({ ahead: 0, behind: 0, uncommitted: { files: [], more: 0 }, committed: { files: [changed('a')], more: 0 } }),
      given({
        branch: null,
        ahead: null,
        behind: null,
        uncommitted: { files: [changed('b.png', { added: null, removed: null })], more: 0 },
        committed: null,
      }),
    )
    expect(find('git-ahead').exists()).toBe(false)
    expect(find('git-behind').exists()).toBe(false)
    expect(group('uncommitted').exists()).toBe(false)
    expect(group('committed').exists()).toBe(true)

    await pass(3000)
    expect(text('git-branch')).toBe('detached @ 5842fd2')
    expect(find('git-ahead').exists()).toBe(false)
    expect(find('git-behind').exists()).toBe(false)
    expect(find('git-file-stat').exists()).toBe(false)
    expect(fileAt('b.png').attributes('aria-label')).toBe('Modified, /w/app/b.png')
    expect(group('committed').exists()).toBe(false)
  })

  it('nothing changed', async () => {
    await showing(given({ uncommitted: { files: [], more: 0 }, committed: null }))
    expect(text('git-message')).toBe('No changes')
    expect(text('git-branch')).toBe('fix/login')
    expect(find('git-group').exists()).toBe(false)
  })

  it('more than is listed', async () => {
    await showing(
      given({
        uncommitted: { files: [changed('a')], more: 12 },
        committed: { files: [changed('b')], more: null },
      }),
    )
    expect(group('uncommitted').get('[data-test=git-more]').text()).toBe('+12 more')
    expect(group('uncommitted').get('[data-test=git-group-title]').text()).toBe('13')
    expect(group('committed').get('[data-test=git-more]').text()).toBe('More files are not listed.')
    expect(group('committed').get('[data-test=git-group-title]').text()).toBe('1+')
  })

  it('the remote could not be checked', async () => {
    setTouchPrimary(true)
    const why = 'Permission denied (publickey).'
    await showing(given({ behind: 0, fetchProblem: why }), given({ fetchProblem: null }))
    const said = `Couldn't check the remote: ${why}`
    const mark = find('git-remote-problem')
    expect(mark.element.tagName).toBe('BUTTON')
    expect(mark.attributes('aria-label')).toBe(said)
    expect(mark.attributes('data-tip')).toBe(said)
    expect(find('git-remote-problem-text').exists()).toBe(false)
    await mark.trigger('click')
    expect(text('git-remote-problem-text')).toBe(said)
    await pass(3000)
    expect(find('git-remote-problem').exists()).toBe(false)
    expect(find('git-remote-problem-text').exists()).toBe(false)
  })

  it('every icon has a name', async () => {
    await showing(
      given({
        fetchProblem: 'no route',
        uncommitted: { files: EVERY_STATUS, more: 0 },
        committed: { files: [changed('a')], more: 0 },
      }),
    )
    const named = (el: Element) => {
      const holder = el.closest<HTMLElement>('[data-tip]')!
      const said = holder.querySelector('.sr-only')?.textContent
      const label = el.closest('[aria-label]')?.getAttribute('aria-label')
      return [said ?? label, holder.dataset.tip]
    }
    const icons = find('git-view').findAll('svg').map((i) => named(i.element))
    const both = (name: string) => [name, name]
    expect(icons).toEqual([
      both('Branch'),
      both('To push'),
      both('To pull'),
      both("Couldn't check the remote: no route"),
      both('Not committed'),
      both('Modified'),
      both('Added'),
      both('Deleted'),
      both('Renamed'),
      both('Committed'),
      both('Modified'),
    ])
    for (const b of find('git-view').findAll('button')) {
      expect((b.element as HTMLElement).tabIndex).toBe(0)
    }
  })
})

describe('why there is nothing to see', () => {
  it.each<[Reply, string]>([
    [error(424, 'GIT_UNREADABLE', 'fatal: bad object'), "Can't read git: fatal: bad object"],
    [error(404, 'FOLDER_NOT_FOUND', 'x'), 'Folder not found'],
    [error(404, 'FOLDER_NOT_FOLLOWED', 'x'), 'No conversation uses this folder now.'],
  ])('git or the folder: $body.error.code', async (reply, said) => {
    await showing(given(), reply)
    expect(files()).toHaveLength(1)
    await pass(3000)
    expect(text('git-message')).toBe(said)
    expect(files()).toHaveLength(0)
    expect(find('git-branch').exists()).toBe(false)
  })

  it.each<[string, Partial<MachineView>, string]>([
    ['offline', { state: 'offline' }, 'box is offline.'],
    ['another version', { compatible: false }, "This machine's Alweice Hub version doesn't match this one."],
    ['too old', { features: ['files'] }, 'box runs Hub 0.8.0. Update it in Machines to see its git changes.'],
  ])('its machine: %s', async (_, over, said) => {
    served([], {}, [inGit('R1', '/r/app')])
    answer(ask('/r/app', 'm1'), given())
    await open('/m/m1/sessions/R1')
    showRight('git')
    await settle()
    expect(files()).toHaveLength(1)
    machinesState.list = [{ ...machinesState.list[0]!, ...over }]
    await pass(6000)
    expect(text('git-message')).toBe(said)
    expect(files()).toHaveLength(0)
    expect(reads()).toHaveLength(1)
  })

  it('no conversation', async () => {
    served([])
    await open('/')
    showRight('git')
    await settle()
    expect(text('git-message')).toBe('Open a conversation to see its git changes.')
    await pass(3000)
    expect(reads()).toEqual([])
  })

  it.each<[Partial<SessionFolder>, string]>([
    [{ kind: 'plain' }, 'This folder is not in git.'],
    [{ kind: 'unknown' }, 'Loading…'],
    [{ kind: 'unknown', gitError: 'git is not there' }, "Can't read git: git is not there"],
    [{ kind: 'unknown', missing: true }, 'Folder not found'],
  ])('a folder that is not in git, or not known to be: %o', async (over, said) => {
    served([inGit('S1', APP, over)])
    await open('/sessions/S1')
    showRight('git')
    await settle()
    expect(text('git-message')).toBe(said)
    await pass(3000)
    expect(reads()).toEqual([])
  })

  it('the Hub does not answer: what is there stays', async () => {
    await showing(given(), 'network-error', given({ branch: 'next' }))
    await pass(3000)
    expect(reads()).toHaveLength(2)
    expect(files()).toHaveLength(1)
    expect(session.phase).toBe('ready')
    await pass(3000)
    expect(text('git-branch')).toBe('next')
  })
})

describe('what it follows', () => {
  it('opening a file', async () => {
    const renamed = EVERY_STATUS[3]!
    await showing(
      given({
        root: '/w/top',
        uncommitted: { files: EVERY_STATUS, more: 0 },
        committed: { files: [renamed], more: 0 },
      }),
    )
    await group('committed').get('[data-test=git-file]').trigger('click')
    await settle()
    const { path, from } = renamed
    expect(activeTab.value).toEqual({
      kind: 'diff',
      machine: 'local',
      root: '/w/top',
      path,
      from,
      group: 'committed',
    })
    const marked = wrapper.findAll('[data-test=git-file][aria-current=true]')
    expect(marked).toHaveLength(1)
    expect(marked[0]!.element.closest('[data-group]')!.getAttribute('data-group')).toBe('committed')
  })

  it('follows the conversation', async () => {
    const slow = later()
    await showing(given(), slow.reply, given())
    answer(ask('/w/two'), given({ branch: 'two', root: '/w/two' }))
    await pass(3000)
    openSession('local', 'S2')
    await wrapper.vm.$nextTick()
    expect(files()).toHaveLength(0)
    await settle()
    expect(text('git-branch')).toBe('two')
    slow.give({ status: 200, body: changes({ branch: 'late' }) })
    await settle()
    expect(text('git-branch')).toBe('two')

    openFile('local', '/w/app/a.txt')
    await settle()
    expect(text('git-branch')).toBe('two')
    openDiff('local', APP, { path: 'src/login.ts', from: null }, 'uncommitted')
    await settle()
    expect(text('git-branch')).toBe('two')

    pinMain()
    openSession('local', 'S1')
    await settle()
    expect(text('git-branch')).toBe('fix/login')
    unpinMain()

    openSession('local', 'S3')
    await settle()
    expect(text('git-message')).toBe('This folder is not in git.')
  })

  it("another machine's folder", async () => {
    served([], {}, [inGit('R1', '/r/app')])
    answer(ask('/r/app', 'm1'), given())
    await open('/m/m1/sessions/R1')
    showRight('git')
    await settle()
    await pass(3000)
    expect(files()).toHaveLength(1)
    expect(reads()).toEqual([ask('/r/app', 'm1'), ask('/r/app', 'm1')])
  })

  it('reads again while it shows', async () => {
    const slow = later()
    await showing(given(), slow.reply, given())
    expect(reads()).toHaveLength(1)
    await pass(2999)
    expect(reads()).toHaveLength(1)
    await pass(1)
    expect(reads()).toHaveLength(2)
    await pass(9000)
    expect(reads()).toHaveLength(2)
    slow.give({ status: 200, body: changes() })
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

    showRight('files')
    await pass(9000)
    expect(reads()).toHaveLength(4)
    showRight('git')
    await settle()
    expect(reads()).toHaveLength(5)
    closeRightPanel()
    await pass(9000)
    expect(reads()).toHaveLength(5)
  })

  it('an update leaves the rows alone', async () => {
    const [a, b, c] = ['a.ts', 'b.ts', 'c.ts'].map((p) => changed(p))
    await showing(
      given({ uncommitted: { files: [a!, c!], more: 0 } }),
      given({ uncommitted: { files: [a!, b!, c!], more: 0 } }),
    )
    const before = files().map((f) => f.element as HTMLElement)
    before[1]!.focus()
    const scroller = find('git-files').element
    scroller.scrollTop = 90
    await pass(3000)
    expect(paths()).toEqual(['a.ts', 'b.ts', 'c.ts'])
    expect(files()[0]!.element).toBe(before[0])
    expect(files()[2]!.element).toBe(before[1])
    expect(document.activeElement).toBe(before[1])
    expect(find('git-files').element).toBe(scroller)
    expect(scroller.scrollTop).toBe(90)
  })
})

describe('a conversation open in another window', () => {
  it('is looked at until this window goes to another one', async () => {
    await showing(given())
    answer(ask('/w/two'), given({ branch: 'two' }))
    answer(ask('/w/three'), given({ branch: 'three' }))
    setElsewhere((tab) => Promise.resolve(tab.kind === 'session' && tab.id === 'S2'))
    const before = activeTab.value
    openSession('local', 'S2')
    showRight('git', { machine: 'local', id: 'S2' })
    await settle()
    expect(activeTab.value).toBe(before)
    expect(text('git-branch')).toBe('two')
    expect(fetched()).toBe('/w/two')
    openSession('local', 'S4')
    await settle()
    expect(text('git-branch')).toBe('three')
    expect(fetched()).toBe('/w/three')
  })

  it('is not looked at any more after a reload', async () => {
    await showing(given())
    answer(ask('/w/two'), given({ branch: 'two' }))
    setElsewhere((tab) => Promise.resolve(tab.kind === 'session' && tab.id === 'S2'))
    openSession('local', 'S2')
    showRight('git', { machine: 'local', id: 'S2' })
    await settle()
    wrapper.unmount()
    resetSession()
    resetSessions()
    resetRightPanel()
    await open('/sessions/S1')
    expect(text('git-branch')).toBe('fix/login')
  })
})
