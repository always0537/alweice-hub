// Paths in an agent's answers and plans that exist on the conversation's machine become links
// (PRD-37 C7): checked only once on screen, the text left as it is, followed on a click or Enter.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Item, Session } from '../src/api'
import { openFolderLink } from '../src/files/extraPanes'
import { transfersView } from '../src/files/transfersView'
import { joinPath } from '../src/files/path'
import { resetPathLinks } from '../src/files/pathLinks'
import { machinesState } from '../src/machines'
import { sessionsState } from '../src/sessions'
import { currentPart, openFile } from '../src/workspace/tabs'
import {
  answer,
  calls,
  intersect,
  intersectAll,
  lastSocket,
  leave,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

vi.mock('../src/workspace/tabs', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/workspace/tabs')>()),
  openFile: vi.fn(),
}))
vi.mock('../src/files/extraPanes', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/files/extraPanes')>()),
  openFolderLink: vi.fn(),
}))

useFakeCore()

beforeEach(() => {
  resetPathLinks()
  sessionsState.sessions = null
  sessionsState.hasAgents = null
  vi.mocked(openFile).mockClear()
  vi.mocked(openFolderLink).mockClear()
})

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

const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }

const view = (items: Item[], session: Partial<Session> = {}) => ({
  status: 200,
  body: {
    items,
    unavailable: false,
    session: sessionOf('S1', { state: 'running', ...session }),
    pending: [],
    queued: [],
    turnRunning: false,
    seq: 5,
    model: null,
    mode: null,
    models: [],
    modes: [],
  },
})

/** Signed in with S1 open (ended unless `session` says otherwise), the events connected. */
async function openS1(items: Item[], session: Partial<Session> = { state: 'ended' }) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', session), sessionOf('S2')], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', view(items, session))
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend(hello)
  await settle()
}

const box = {
  id: 'm1',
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
  features: ['files'],
}
const remote = (path: string) => `/api/machines/m1/api${path}`

/** Signed in with machine m1 (`machine` over it), whose S1 (running, in `/r`) is open. */
async function openRemote(items: Item[], machine: Record<string, unknown> = {}) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', {
    status: 200,
    body: { machines: [{ ...box, ...machine }], configHosts: [] },
  })
  answer(`GET ${remote('/sessions')}`, {
    status: 200,
    body: {
      sessions: [sessionOf('S1', { state: 'running', cwd: '/r' })],
      seq: 4,
      run: 'Ra',
    },
  })
  answer(`GET ${remote('/agents')}`, { status: 200, body: { agents: [agent] } })
  answer(`GET ${remote('/sessions/S1/items')}`, view(items, { cwd: '/r' }))
  await open('/m/m1/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ ...hello, data: { run: 'R', machines: { m1: 'Ra' } } })
  await settle()
}

const u = (text = 'do it'): Item => ({ type: 'user', text })
const a = (text: string): Item => ({ type: 'assistant', text })

const stats = () => calls.filter((c) => c.path.endsWith('/api/files/stat'))
const statPaths = (i: number) => JSON.parse(stats()[i]!.body!).paths as string[]
const links = () => wrapper.findAll('[data-test=path-link]')
const codeOf = (text: string) => {
  const found = wrapper.findAll('.md code').find((c) => c.text() === text)
  if (!found) throw new Error(`no code "${text}"`)
  return found
}
const stat = (...items: Array<{ path: string; kind: string }>) =>
  answer('POST /api/files/stat', { status: 200, body: { items } })

const ANSWER =
  'See `src/a.ts:42`, `docs/`, `nope.md`, `npm install`, `https://e.com/x.md`, `\\\\srv\\s\\x`.'

describe('paths in an answer (V6, V7)', () => {
  it('become links once they show and exist, with their text untouched', async () => {
    await openS1([u(), a(ANSWER)])
    const before = wrapper.findAll('.md code').map((c) => c.element.innerHTML)
    expect(before).toHaveLength(6)
    expect(stats()).toHaveLength(0)
    expect(links()).toHaveLength(0)

    const docs = joinPath('local', '/w', 'docs/')
    stat(
      { path: '/w/src/a.ts', kind: 'file' },
      { path: '/w/docs', kind: 'dir' },
      { path: '/w/nope.md', kind: 'missing' },
    )
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
    expect(JSON.parse(stats()[0]!.body!)).toEqual({
      paths: ['/w/src/a.ts', docs, '/w/nope.md'],
      probe: true,
    })
    expect(links().map((l) => l.text())).toEqual(['src/a.ts:42', 'docs/'])
    for (const l of links()) {
      expect(l.classes()).toContain('path-link')
      expect(l.attributes('role')).toBe('link')
      expect(l.attributes('tabindex')).toBe('0')
    }
    expect(codeOf('nope.md').attributes('role')).toBeUndefined()
    expect(wrapper.findAll('.md code').map((c) => c.element.innerHTML)).toEqual(before)
  })

  it('open a file at its line, a folder in the files panel; Enter too', async () => {
    await openS1([
      u(),
      a(`${ANSWER}\n\n\`\`\`\nsrc/a.ts\n\`\`\`\n\nAnd [\`b.ts\`](https://e.com).`),
    ])
    stat(
      { path: '/w/src/a.ts', kind: 'file' },
      { path: '/w/docs', kind: 'dir' },
      { path: '/w/nope.md', kind: 'missing' },
    )
    intersectAll()
    await settle()
    // Neither the code block nor the code in a link was asked about.
    expect(statPaths(0)).toHaveLength(3)

    await codeOf('src/a.ts:42').trigger('click')
    expect(openFile).toHaveBeenCalledWith('local', '/w/src/a.ts', 42, currentPart.value)
    // The transfers list open over the tree closes: the folder shows.
    transfersView.open = true
    await codeOf('docs/').trigger('click')
    expect(openFolderLink).toHaveBeenCalledWith('local', '/w/docs')
    expect(transfersView.open).toBe(false)
    expect(openFile).toHaveBeenCalledTimes(1)

    await codeOf('src/a.ts:42').trigger('keydown', { key: 'Enter' })
    expect(openFile).toHaveBeenCalledTimes(2)
    await codeOf('docs/').trigger('keydown', { key: 'Enter' })
    expect(openFolderLink).toHaveBeenCalledTimes(2)

    await codeOf('nope.md').trigger('click')
    await codeOf('nope.md').trigger('keydown', { key: 'Enter' })
    await wrapper.find('.md pre code').trigger('click')
    await codeOf('b.ts').trigger('click')
    expect(openFile).toHaveBeenCalledTimes(2)
    expect(openFolderLink).toHaveBeenCalledTimes(2)
  })
})

describe('what is checked (V8, V9)', () => {
  it('only what is on screen, and once', async () => {
    await openS1([u(), a('First `one.ts`.'), u('more'), a('Second `two.ts`.')])
    stat({ path: '/w/one.ts', kind: 'file' })
    intersect(codeOf('one.ts').element)
    await settle()
    expect(stats()).toHaveLength(1)
    expect(statPaths(0)).toEqual(['/w/one.ts'])

    stat({ path: '/w/two.ts', kind: 'missing' })
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(2)
    expect(statPaths(1)).toEqual(['/w/two.ts'])
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(2)
  })

  it('keeps links while an answer streams, and asks again when shown again', async () => {
    await openS1([u()], { state: 'running' })
    let seq = 5
    const text = async (delta: string) => {
      lastSocket().serverSend({
        machine: 'local',
        seq: ++seq,
        type: 'session.text',
        session: 'S1',
        data: { messageId: 'm1', delta },
      })
      await settle()
    }
    lastSocket().serverSend({ machine: 'local', seq: ++seq, type: 'session.turn_started', session: 'S1', data: {} })
    await text('A `a.ts` and `b.ts` and `dir/`.')
    stat(
      { path: '/w/a.ts', kind: 'file' },
      { path: '/w/b.ts', kind: 'missing' },
      { path: '/w/dir', kind: 'dir' },
    )
    intersectAll()
    await settle()
    expect(links().map((l) => l.text())).toEqual(['a.ts', 'dir/'])

    // The answer draws again with every piece: the links stay, nothing is asked again.
    await text(' More: ')
    await text('`a.ts` and `b.ts`')
    expect(links().map((l) => l.text())).toEqual(['a.ts', 'dir/', 'a.ts'])
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)

    // Another conversation, then back: what was missing is asked again, and only that.
    answer('GET /api/sessions/S2/items', view([u(), a('Nothing here.')]))
    await router.push('/sessions/S2')
    await settle()
    await router.push('/sessions/S1')
    await settle()
    expect(links().map((l) => l.text())).toEqual(['a.ts', 'dir/', 'a.ts'])
    stat({ path: '/w/b.ts', kind: 'file' })
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(2)
    expect(statPaths(1)).toEqual(['/w/b.ts'])
    expect(links().map((l) => l.text())).toEqual(['a.ts', 'b.ts', 'dir/', 'a.ts', 'b.ts'])
  })
})

describe('a check that failed', () => {
  it('is tried again once the answer comes back on screen', async () => {
    await openS1([u(), a('See `a.ts`.')])
    answer('POST /api/files/stat', 'network-error')
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
    expect(links()).toHaveLength(0)
    // Still on screen: not asked again at once.
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)

    stat({ path: '/w/a.ts', kind: 'file' })
    leave()
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(2)
    expect(links().map((l) => l.text())).toEqual(['a.ts'])
  })

  it('is not tried again at once while the answer streams', async () => {
    await openS1([u()], { state: 'running' })
    let seq = 5
    const send = async (type: string, data: unknown) => {
      lastSocket().serverSend({ machine: 'local', seq: ++seq, type: `session.${type}`, session: 'S1', data })
      await settle()
    }
    await send('turn_started', {})
    await send('text', { messageId: 'm1', delta: 'See `a.ts`.' })
    answer('POST /api/files/stat', 'network-error')
    intersectAll()
    await settle()
    await send('text', { messageId: 'm1', delta: ' More.' })
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
  })
})

describe('another machine (V10)', () => {
  it('checks there, and drops the links while it is offline', async () => {
    await openRemote([u(), a('See `src/a.ts`.')])
    answer(`POST ${remote('/files/stat')}`, {
      status: 200,
      body: { items: [{ path: '/r/src/a.ts', kind: 'file' }] },
    })
    intersectAll()
    await settle()
    expect(stats().map((c) => c.path)).toEqual([remote('/files/stat')])
    expect(statPaths(0)).toEqual(['/r/src/a.ts'])
    expect(links()).toHaveLength(1)

    machinesState.list[0]!.state = 'offline'
    await settle()
    expect(links()).toHaveLength(0)
    const code = codeOf('src/a.ts')
    expect(code.classes()).not.toContain('path-link')
    expect(code.attributes('role')).toBeUndefined()
    expect(code.attributes('tabindex')).toBeUndefined()
    await code.trigger('click')
    await code.trigger('keydown', { key: 'Enter' })
    expect(openFile).not.toHaveBeenCalled()

    machinesState.list[0]!.state = 'connected'
    await settle()
    expect(links()).toHaveLength(1)
    expect(stats()).toHaveLength(1)
    await codeOf('src/a.ts').trigger('click')
    expect(openFile).toHaveBeenCalledWith('m1', '/r/src/a.ts', undefined, currentPart.value)
  })

  it('has no links on a Hub without file routes', async () => {
    await openRemote([u(), a('See `src/a.ts`.')], { features: undefined })
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(0)
    expect(links()).toHaveLength(0)
  })
})

describe('a plan waiting for approval (V11)', () => {
  it('links its paths too', async () => {
    await openS1([u()], { state: 'running' })
    lastSocket().serverSend({
      machine: 'local',
      seq: 6,
      type: 'session.request',
      session: 'S1',
      data: {
        requestId: 'g1-r1',
        kind: 'plan',
        title: 'Plan',
        body: 'Change `src/a.ts`.',
        options: [{ id: 'go', label: 'Go' }],
      },
    })
    await settle()
    expect(wrapper.find('[data-test=request] .md').exists()).toBe(true)
    stat({ path: '/w/src/a.ts', kind: 'file' })
    intersectAll()
    await settle()
    expect(statPaths(0)).toEqual(['/w/src/a.ts'])
    await wrapper.get('[data-test=request] [data-test=path-link]').trigger('click')
    expect(openFile).toHaveBeenCalledWith('local', '/w/src/a.ts', undefined, currentPart.value)
  })
})
