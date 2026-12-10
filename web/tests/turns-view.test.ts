// The conversation drawn as turns (PRD-11): an ended turn folds to its summary row, consecutive
// tool calls fold into a group, the running turn stays open, and every item carries its place.
import { beforeEach, describe, expect, it } from 'vitest'
import type { Item, Session } from '../src/api'
import { layoutTurns, type Turn } from '../src/components/conversation/turns'
import { sessionsState } from '../src/sessions'
import { texts } from '../src/texts'
import {
  answer,
  lastSocket,
  open,
  sessionOf,
  settle,
  state,
  unfold,
  useFakeCore,
  wrapper,
} from './harness'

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
const n = (text = 'Interrupted.'): Item => ({ type: 'notice', text })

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

/** An event of S1. */
const ev = (seq: number, type: string, data: unknown = {}) => ({
  machine: 'local',
  seq,
  type: `session.${type}`,
  session: 'S1',
  data,
})

async function send(...events: unknown[]) {
  for (const e of events) lastSocket().serverSend(e)
  await settle()
}

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const allByTest = (name: string) => wrapper.findAll(`[data-test=${name}]`)

/**
 * What the conversation shows, top to bottom: each item's `data-index`, `S` for a turn's summary
 * row, `G<key>` for a group's summary row.
 */
const seq = () =>
  wrapper
    .findAll('[data-test=item], [data-test=turn-summary], [data-test=group-summary]')
    .map((el) => {
      const test = el.attributes('data-test')
      if (test === 'turn-summary') return 'S'
      if (test === 'group-summary') {
        return `G${el.element.closest('[data-test=group]')!.getAttribute('data-group-key')}`
      }
      return el.attributes('data-index')
    })

const turnSummary = () => byTest('turn-summary')
const summaryOf = (items: Item[]) =>
  (layoutTurns({ items, running: false })[0] as { type: 'turn' } & Turn).summary!

// [u0, a1, t2, t3, r4, a5, t6, a7, a8]
const ended9 = () => [
  u(),
  a('first'),
  t(),
  t({ kind: 'read', target: 'a.txt' }),
  r(),
  a('second'),
  t({ kind: 'edit', target: 'b.txt' }),
  a('answer one'),
  a('answer two'),
]

describe('turns', () => {
  it('an ended turn folds to its summary', async () => {
    const items = ended9()
    await openS1(items)
    expect(seq()).toEqual(['0', 'S', '7', '8'])
    expect(turnSummary().attributes('aria-expanded')).toBe('false')
    expect(byTest('turn-text').text()).toBe(texts.turnSummary(summaryOf(items)))
    expect(byTest('turn-text').text()).toBe('1 edit · 1 command · 1 read · 1 request · 2 messages')
    expect(byTest('turn').attributes('data-folded')).toBe('true')
    for (const hidden of ['1', '2', '3', '4', '5', '6']) {
      expect(wrapper.find(`[data-index="${hidden}"]`).exists()).toBe(false)
    }
    // Every item shown carries its place.
    expect(allByTest('item').every((li) => li.attributes('data-index') !== undefined)).toBe(true)
  })

  it('a turn opens and closes', async () => {
    await openS1(ended9())
    await turnSummary().trigger('click')
    expect(turnSummary().attributes('aria-expanded')).toBe('true')
    expect(byTest('turn').attributes('data-folded')).toBe('false')
    expect(seq()).toEqual(['0', 'S', '1', 'G2', '4', '5', '6', '7', '8'])
    const group = byTest('group')
    expect(group.attributes('data-group-key')).toBe('2')
    expect(group.find('[data-test=group-summary]').attributes('aria-expanded')).toBe('false')
    expect(wrapper.find('[data-index="2"]').exists()).toBe(false)
    expect(wrapper.find('[data-index="3"]').exists()).toBe(false)

    await turnSummary().trigger('click')
    expect(turnSummary().attributes('aria-expanded')).toBe('false')
    expect(seq()).toEqual(['0', 'S', '7', '8'])
  })

  it('no summary without a middle', async () => {
    await openS1([u(), a()])
    expect(turnSummary().exists()).toBe(false)
    expect(seq()).toEqual(['0', '1'])
    wrapper.unmount()

    // Ending with a tool: the summary row, then the next turn.
    sessionsState.sessions = null
    await openS1([u(), a(), t(), u('next'), a()])
    expect(seq()).toEqual(['0', 'S', '3', '4'])
    wrapper.unmount()

    // A notice follows the summary row.
    sessionsState.sessions = null
    await openS1([u(), t(), t(), n()])
    expect(seq()).toEqual(['0', 'S', '3'])
  })

  it('tools group, a single tool does not', async () => {
    await openS1([u(), t(), t({ kind: 'read', target: 'a.txt' }), a(), t(), a()])
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', 'G1', '3', '4', '5'])
    const groupSummary = byTest('group-summary')
    expect(groupSummary.attributes('aria-expanded')).toBe('false')
    expect(byTest('group-text').text()).toBe('1 command · 1 read')
    expect(byTest('group').findAll('[data-test=tool]')).toHaveLength(0)
    // The tool on its own is a card, outside any group.
    const single = wrapper.find('[data-index="4"]')
    expect(single.find('[data-test=tool]').exists()).toBe(true)
    expect(single.element.closest('[data-test=group]')).toBeNull()
    expect(allByTest('group-summary')).toHaveLength(1)

    await groupSummary.trigger('click')
    expect(groupSummary.attributes('aria-expanded')).toBe('true')
    expect(seq()).toEqual(['0', 'S', 'G1', '1', '2', '3', '4', '5'])
    expect(byTest('group').findAll('[data-test=tool]')).toHaveLength(2)
    await groupSummary.trigger('click')
    expect(byTest('group').findAll('[data-test=tool]')).toHaveLength(0)
  })

  it('failures are counted, not opened', async () => {
    const failed = { ok: false, output: 'boom' }
    await openS1([u(), t(failed), t(failed), a(), t(failed), a()])
    expect(byTest('turn-failed').text()).toBe('· 3 failed')
    expect(byTest('turn-failed').classes()).toContain('text-error')
    expect(turnSummary().attributes('aria-expanded')).toBe('false')
    expect(allByTest('tool')).toHaveLength(0)

    await turnSummary().trigger('click')
    expect(byTest('group-failed').text()).toBe('· 2 failed')
    expect(byTest('group-failed').classes()).toContain('text-error')
    expect(byTest('group-summary').attributes('aria-expanded')).toBe('false')
    // The failed call on its own is a card, opened as before.
    const single = wrapper.find('[data-index="4"] [data-test=tool]')
    expect(single.attributes('data-state')).toBe('failed')
    expect(single.find('[data-test=tool-body]').exists()).toBe(true)

    await byTest('group-summary').trigger('click')
    const cards = byTest('group').findAll('[data-test=tool]')
    expect(cards).toHaveLength(2)
    for (const card of cards) {
      expect(card.attributes('data-state')).toBe('failed')
      expect(card.find('[data-test=tool-body]').exists()).toBe(true)
    }
    wrapper.unmount()

    // Nothing failed: no "failed" anywhere.
    sessionsState.sessions = null
    await openS1([u(), t(), t(), a(), t(), a()])
    expect(byTest('turn-failed').exists()).toBe(false)
    await unfold()
    expect(byTest('group-failed').exists()).toBe(false)
    expect(byTest('items').text()).not.toContain('failed')
  })

  it('the running turn stays open', async () => {
    const running = { state: 'running' as const }
    await openS1(
      [u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2', ok: null })],
      running,
      { turnRunning: true },
    )
    expect(turnSummary().exists()).toBe(false)
    expect(byTest('turn').attributes('data-folded')).toBe('false')
    expect(seq()).toEqual(['0', 'G1'])
    expect(byTest('group-text').text()).toBe('2 commands')
    const current = byTest('group-current')
    expect(current.text()).toBe('Run cargo test')
    const mark = current.find('.mark-working')
    expect(mark.attributes('role')).toBe('img')
    expect(mark.attributes('aria-label')).toBe('Running')

    // The count follows the calls; the running one is on the right until its result.
    await send(ev(6, 'tool_result', { toolCallId: 'c2', ok: true, output: 'fine' }))
    expect(byTest('group-current').exists()).toBe(false)
    await send(
      ev(7, 'tool_call', {
        toolCallId: 'c3',
        title: 'Read a.txt',
        kind: 'read',
        target: 'a.txt',
      }),
    )
    expect(byTest('group-text').text()).toBe('2 commands · 1 read')
    expect(byTest('group-current').text()).toBe('Read a.txt')
    await send(ev(8, 'tool_result', { toolCallId: 'c3', ok: true, output: 'x' }))
    expect(byTest('group-current').exists()).toBe(false)
    expect(turnSummary().exists()).toBe(false)
  })

  it('notices sit after the summary, resumed between turns', async () => {
    const running = { state: 'running' as const }
    await openS1(
      [u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2', ok: null })],
      running,
      { turnRunning: true },
    )
    await send(ev(6, 'turn_ended', { reason: 'interrupted' }))
    expect(seq()).toEqual(['0', 'S', '3'])
    expect(wrapper.find('[data-index="3"]').text()).toBe('Interrupted.')
    expect(turnSummary().attributes('aria-expanded')).toBe('false')
    wrapper.unmount()

    // Resumed is drawn between two turns, the same folded or open.
    sessionsState.sessions = null
    const resumed: Item = { type: 'notice', text: 'Resumed this conversation.', kind: 'resumed' }
    await openS1([u(), a(), resumed, u('again'), a()])
    expect(seq()).toEqual(['0', '1', '2', '3', '4'])
    expect(wrapper.find('[data-index="2"]').element.closest('[data-test=turn]')).toBeNull()
    wrapper.unmount()

    sessionsState.sessions = null
    await openS1([u(), t(), a(), resumed, u('again'), a()])
    expect(seq()).toEqual(['0', 'S', '2', '3', '4', '5'])
    expect(wrapper.find('[data-index="3"]').element.closest('[data-test=turn]')).toBeNull()
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', '2', '3', '4', '5'])
    expect(wrapper.find('[data-index="3"]').element.closest('[data-test=turn]')).toBeNull()
  })
})
