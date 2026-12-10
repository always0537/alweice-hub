// The conversation drawn as turns (PRD-11): an ended turn folds to its summary row, consecutive
// tool calls fold into a group, the running turn stays open, and every item carries its place.
import { beforeEach, describe, expect, it } from 'vitest'
import type { Item, Session } from '../src/api'
import { layoutTurns, type Turn } from '../src/components/conversation/turns'
import { sessionsState } from '../src/sessions'
import { texts } from '../src/texts'
import { answer, lastSocket, open, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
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

/** What `GET /api/sessions/S1/items` answers. */
const viewOf = (over: Record<string, unknown> = {}, session: Partial<Session> = {}) => ({
  items: [],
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
  ...over,
})

/** Signed in with S1 open (ended unless `session` says otherwise), the events connected. */
async function openS1(items: Item[], session: Partial<Session> = { state: 'ended' }, over = {}) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', session)], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', {
    status: 200,
    body: viewOf({ items, ...over }, session),
  })
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

// Items by their letter in the SPEC: user, assistant, tool, request, notice, Resumed notice.
const u = (text = 'do it'): Item => ({ type: 'user', text })
const a = (text = 'ok'): Item => ({ type: 'assistant', text })
const t = (over: Record<string, unknown> = {}): Item =>
  ({
    type: 'tool',
    title: 'cargo test',
    ok: true,
    kind: 'execute',
    target: 'cargo test',
    input: null,
    output: 'fine',
    diff: null,
    truncated: false,
    ...over,
  }) as Item
const r = (): Item =>
  ({ type: 'request', kind: 'permission', title: 'Allow?', label: 'Allow' }) as Item

/** The `data-index` of every item on the page, in order. */
const indexes = () =>
  wrapper.findAll('[data-test=item]').map((li) => li.attributes('data-index'))

describe('summary rows', () => {
  it('summary texts', () => {
    const items = [u(), a(), t(), t({ kind: 'edit' }), r(), a(), t({ ok: false }), a(), a()]
    const turn = layoutTurns({ items, running: false })[0] as { type: 'turn' } & Turn
    // One edit and two commands (one failed), a request outside the group, two messages.
    expect(texts.turnSummary(turn.summary!)).toBe('1 edit · 2 commands · 1 request · 2 messages')
    expect(texts.failedCount(turn.summary!.failed)).toBe('· 1 failed')
  })
})

describe('item indexes', () => {
  it('every item carries its place in the items', async () => {
    await openS1([u(), a()])
    expect(indexes()).toEqual(['0', '1'])
  })
})
