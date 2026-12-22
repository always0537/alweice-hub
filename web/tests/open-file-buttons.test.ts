// The Open file button of a changed file's row and of a tool card that reads or writes one file
// (PRD-37 C7): its place kept until the file is found to exist, beside the row's own button.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import type { Item, Session, ToolDiff, ToolItem } from '../src/api'
import ChangedFiles from '../src/components/conversation/ChangedFiles.vue'
import ToolCard from '../src/components/conversation/ToolCard.vue'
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
  later,
  leave,
  open,
  sessionOf,
  setTouchPrimary,
  settle,
  state,
  unfold,
  useFakeCore,
  wrapper,
} from './harness'

vi.mock('../src/workspace/tabs', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../src/workspace/tabs')>()),
  openFile: vi.fn(),
}))

useFakeCore()

beforeEach(() => {
  resetPathLinks()
  sessionsState.sessions = null
  sessionsState.hasAgents = null
  vi.mocked(openFile).mockClear()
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
    session: sessionOf('S1', { state: 'ended', ...session }),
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

/** Signed in with S1 (ended unless `session` says otherwise) open, the events connected. */
async function openS1(items: Item[], session: Partial<Session> = { state: 'ended' }) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', session)], seq: 0, run: 'R' },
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
    body: { sessions: [sessionOf('S1', { state: 'running', cwd: '/r' })], seq: 4, run: 'Ra' },
  })
  answer(`GET ${remote('/agents')}`, { status: 200, body: { agents: [agent] } })
  answer(`GET ${remote('/sessions/S1/items')}`, view(items, { state: 'running', cwd: '/r' }))
  await open('/m/m1/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ ...hello, data: { run: 'R', machines: { m1: 'Ra' } } })
  await settle()
}

const u = (text = 'do it'): Item => ({ type: 'user', text })
const a = (text = 'done'): Item => ({ type: 'assistant', text })
const tool = (over: Partial<ToolItem>): ToolItem => ({
  type: 'tool',
  title: 'Tool',
  ok: true,
  kind: 'execute',
  target: null,
  input: null,
  output: 'fine',
  diff: null,
  truncated: false,
  ...over,
})
const oneLine = (path: string): ToolDiff => ({ path, oldText: 'old\n', newText: 'new\n' })
const edit = (path: string, over: Partial<ToolItem> = {}) =>
  tool({ title: `Edit ${path}`, kind: 'edit', target: path, output: null, diff: oneLine(path), ...over })
const read = (path: string) => tool({ title: `Read ${path}`, kind: 'read', target: path })

const stats = () => calls.filter((c) => c.path.endsWith('/api/files/stat'))
const statPaths = (i: number) => JSON.parse(stats()[i]!.body!).paths as string[]
const stat = (...items: Array<{ path: string; kind: string }>) =>
  answer('POST /api/files/stat', { status: 200, body: { items } })
const rows = () => wrapper.findAll('[data-test=changed-file]')
const rowOf = (path: string) => {
  const found = rows().find((r) => r.find('[data-test=changed-file-path]').text() === path)
  if (!found) throw new Error(`no row ${path}`)
  return found
}
const cards = () => wrapper.findAll('[data-test=tool]')
const cardOf = (title: string) => {
  const found = cards().find((c) => c.find('[data-test=tool-title]').text().includes(title))
  if (!found) throw new Error(`no card ${title}`)
  return found
}

const CHANGED = [u(), edit('src/a.ts'), edit('/x/b.ts'), edit('gone.rs'), edit('lib'), a()]

describe('changed files (V12)', () => {
  it('a button beside each row, shown once its file exists', async () => {
    await openS1(CHANGED)
    expect(rows()).toHaveLength(4)
    for (const r of rows()) {
      const btn = r.get('[data-test=changed-file-open]')
      expect(btn.classes()).toContain('invisible')
      expect(btn.attributes('aria-label')).toBe('Open file')
      expect(btn.attributes('data-tip')).toBe('Open file')
      expect(btn.classes()).toEqual(
        expect.arrayContaining([
          'opacity-0',
          'group-hover/file:opacity-100',
          'group-focus-within/file:opacity-100',
        ]),
      )
      // Beside the row's own button, not inside it.
      expect(btn.element.closest('[data-test=changed-file-toggle]')).toBeNull()
    }
    expect(stats()).toHaveLength(0)

    stat(
      { path: '/w/src/a.ts', kind: 'file' },
      { path: '/x/b.ts', kind: 'file' },
      { path: '/w/gone.rs', kind: 'missing' },
      { path: '/w/lib', kind: 'dir' },
    )
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
    expect(statPaths(0)).toEqual(['/w/src/a.ts', '/x/b.ts', '/w/gone.rs', '/w/lib'])
    const invisible = (p: string) =>
      rowOf(p).get('[data-test=changed-file-open]').classes().includes('invisible')
    expect(['src/a.ts', '/x/b.ts', 'gone.rs', 'lib'].map(invisible)).toEqual([
      false,
      false,
      true,
      true,
    ])

    const toggle = rowOf('src/a.ts').get('[data-test=changed-file-toggle]')
    await rowOf('src/a.ts').get('[data-test=changed-file-open]').trigger('click')
    expect(openFile).toHaveBeenCalledWith('local', '/w/src/a.ts', undefined, currentPart.value)
    expect(toggle.attributes('aria-expanded')).toBe('false')
    expect(rowOf('src/a.ts').find('[data-test=changed-file-body]').exists()).toBe(false)

    await toggle.trigger('click')
    expect(toggle.attributes('aria-expanded')).toBe('true')
    expect(rowOf('src/a.ts').find('[data-test=changed-file-body]').exists()).toBe(true)
    expect(openFile).toHaveBeenCalledTimes(1)
  })

  it('always shows on a touch device', async () => {
    setTouchPrimary(true)
    await openS1(CHANGED)
    const btn = rowOf('src/a.ts').get('[data-test=changed-file-open]')
    expect(btn.classes()).not.toContain('opacity-0')
  })
})

describe('a check that failed', () => {
  it('is tried again once the row comes back on screen', async () => {
    await openS1([u(), edit('src/a.ts'), a()])
    answer('POST /api/files/stat', 'network-error')
    intersectAll()
    await settle()
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
    const btn = () => rowOf('src/a.ts').get('[data-test=changed-file-open]')
    expect(btn().classes()).toContain('invisible')

    stat({ path: '/w/src/a.ts', kind: 'file' })
    leave()
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(2)
    expect(btn().classes()).not.toContain('invisible')
  })
})

describe('tool cards (V13)', () => {
  it('a button on a card that reads or edits one file', async () => {
    await openS1([
      u(),
      read('src/r.ts'),
      edit('src/e.ts'),
      edit('src/m.ts', { input: 'src/n.ts' }),
      tool({ title: 'Search x', kind: 'search', target: 'src/' }),
      tool({
        title: 'Show picture',
        kind: 'picture',
        ok: false,
        output: 'no',
        picture: { id: null, path: '/w/p.html', title: 'P' },
      }),
      a(),
    ])
    // Folded away: nothing on screen to check.
    expect(cards().some((c) => c.text().includes('src/r.ts'))).toBe(false)
    intersectAll()
    await settle()
    expect(stats().filter((c) => c.body!.includes('src/r.ts'))).toHaveLength(0)

    await unfold()
    expect(cardOf('src/r.ts').find('[data-test=tool-open]').exists()).toBe(true)
    expect(cardOf('src/e.ts').find('[data-test=tool-open]').exists()).toBe(true)
    expect(cardOf('src/m.ts').find('[data-test=tool-open]').exists()).toBe(false)
    expect(cardOf('Search').find('[data-test=tool-open]').exists()).toBe(false)
    expect(cardOf('picture').find('[data-test=tool-open]').exists()).toBe(false)

    const btn = () => cardOf('src/r.ts').get('[data-test=tool-open]')
    expect(btn().classes()).toEqual(
      expect.arrayContaining(['invisible', 'opacity-0', 'group-hover/tool:opacity-100']),
    )
    expect(btn().attributes('aria-label')).toBe('Open file')
    stat({ path: '/w/src/r.ts', kind: 'file' })
    intersect(cardOf('src/r.ts').element)
    await settle()
    expect(statPaths(stats().length - 1)).toEqual(['/w/src/r.ts'])
    expect(btn().classes()).not.toContain('invisible')

    stat({ path: '/w/src/e.ts', kind: 'file' })
    intersect(cardOf('src/e.ts').element)
    await settle()
    expect(cardOf('src/e.ts').get('[data-test=tool-open]').classes()).not.toContain('invisible')

    const head = () => cardOf('src/r.ts').get('button')
    await btn().trigger('click')
    expect(openFile).toHaveBeenCalledWith('local', '/w/src/r.ts', undefined, currentPart.value)
    expect(head().attributes('aria-expanded')).toBe('false')
    expect(btn().element.closest('button[aria-expanded]')).toBeNull()
    await head().trigger('click')
    expect(head().attributes('aria-expanded')).toBe('true')
    expect(cardOf('src/r.ts').find('[data-test=tool-body]').exists()).toBe(true)
    expect(openFile).toHaveBeenCalledTimes(1)
  })

  it('a write asks again once its result comes', async () => {
    await openS1([u()], { state: 'running' })
    const event = (seq: number, type: string, data: unknown) =>
      lastSocket().serverSend({ machine: 'local', seq, type: `session.${type}`, session: 'S1', data })
    event(6, 'turn_started', {})
    event(7, 'tool_call', { toolCallId: 't1', title: 'Write new.ts', kind: 'write', target: 'new.ts' })
    await settle()
    await unfold()
    stat({ path: '/w/new.ts', kind: 'missing' })
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
    const btn = () => cardOf('new.ts').get('[data-test=tool-open]')
    expect(btn().classes()).toContain('invisible')

    stat({ path: '/w/new.ts', kind: 'file' })
    event(8, 'tool_result', { toolCallId: 't1', ok: true })
    await settle()
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(2)
    expect(statPaths(1)).toEqual(['/w/new.ts'])
    expect(btn().classes()).not.toContain('invisible')
  })

  it('a write whose result comes while its check is on its way asks again', async () => {
    await openS1([u()], { state: 'running' })
    const event = (seq: number, type: string, data: unknown) =>
      lastSocket().serverSend({ machine: 'local', seq, type: `session.${type}`, session: 'S1', data })
    event(6, 'turn_started', {})
    event(7, 'tool_call', { toolCallId: 't1', title: 'Write new.ts', kind: 'write', target: 'new.ts' })
    await settle()
    await unfold()
    const first = later()
    answer('POST /api/files/stat', first.reply)
    intersectAll()
    await settle()
    event(8, 'tool_result', { toolCallId: 't1', ok: true })
    await settle()
    first.give({ status: 200, body: { items: [{ path: '/w/new.ts', kind: 'missing' }] } })
    await settle()

    stat({ path: '/w/new.ts', kind: 'file' })
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(2)
    expect(cardOf('new.ts').get('[data-test=tool-open]').classes()).not.toContain('invisible')
  })

  it('a failed check waits until the row comes back on screen, also after a new row', async () => {
    await openS1([u()], { state: 'running' })
    const event = (seq: number, type: string, data: unknown) =>
      lastSocket().serverSend({ machine: 'local', seq, type: `session.${type}`, session: 'S1', data })
    event(6, 'turn_started', {})
    event(7, 'tool_call', { toolCallId: 't1', title: 'Read r.ts', kind: 'read', target: 'r.ts' })
    await settle()
    await unfold()
    answer('POST /api/files/stat', 'network-error')
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
    // The card draws again with its result: still not asked again while it stays on screen.
    event(8, 'tool_result', { toolCallId: 't1', ok: true, output: 'x' })
    await settle()
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(1)
  })
})

describe('no buttons (V14)', () => {
  afterEach(() => {
    machinesState.list = []
  })

  it('while the machine is offline or its Hub has no file routes', async () => {
    const items = [u(), read('src/r.ts'), edit('src/e.ts'), a()]
    await openRemote(items)
    await unfold()
    expect(wrapper.findAll('[data-test=changed-file-open]')).toHaveLength(1)
    expect(wrapper.findAll('[data-test=tool-open]')).toHaveLength(2)

    machinesState.list[0]!.state = 'offline'
    await settle()
    expect(wrapper.findAll('[data-test=changed-file-open]')).toHaveLength(0)
    expect(wrapper.findAll('[data-test=tool-open]')).toHaveLength(0)
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(0)
  })

  it('on a Hub without file routes', async () => {
    await openRemote([u(), read('src/r.ts'), edit('src/e.ts'), a()], { features: undefined })
    await unfold()
    expect(wrapper.findAll('[data-test=changed-file-open]')).toHaveLength(0)
    expect(wrapper.findAll('[data-test=tool-open]')).toHaveLength(0)
    intersectAll()
    await settle()
    expect(stats()).toHaveLength(0)
  })

  it('outside a conversation', async () => {
    const files = mount(ChangedFiles, {
      props: { files: [{ path: '/w/a.ts', added: 1, removed: 1, diffs: [0] }], items: [edit('/w/a.ts')] },
    })
    const card = mount(ToolCard, { props: { tool: read('/w/a.ts'), live: false } })
    intersectAll()
    expect(files.find('[data-test=changed-file-open]').exists()).toBe(false)
    expect(card.find('[data-test=tool-open]').exists()).toBe(false)
    expect(stats()).toHaveLength(0)
    files.unmount()
    card.unmount()
  })
})
