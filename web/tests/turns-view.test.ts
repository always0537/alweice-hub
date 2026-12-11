// The conversation drawn as turns (PRD-11): an ended turn folds to its summary row, consecutive
// tool calls fold into a group, the running turn stays open, and every item carries its place.
import { beforeEach, describe, expect, it } from 'vitest'
import type { Item, Session } from '../src/api'
import ConversationView from '../src/components/conversation/ConversationView.vue'
import { foldControlKey, type FoldControl } from '../src/components/conversation/fold'
import { layoutTurns, type Turn } from '../src/components/conversation/turns'
import { sessionsState } from '../src/sessions'
import { texts } from '../src/texts'
import {
  answer,
  calls,
  lastSocket,
  open,
  router,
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

/** The conversation's `FoldControl` (only the test reaches into Vue's internals for it). */
function foldControl(): FoldControl {
  const view = wrapper.findComponent(ConversationView)
  const provides = (view.vm.$ as unknown as { provides: Record<symbol, FoldControl> }).provides
  return provides[foldControlKey as symbol]!
}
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

// A turn whose middle is one group, once folded, opens to the group's items without its row
// (PRD-16).
describe('a turn of one group', () => {
  /** Whether the element of item `index` is inside a group. */
  const inGroup = (index: number) =>
    wrapper.find(`[data-index="${index}"]`).element.closest('[data-test=group]') !== null

  it('a turn of one group opens to its cards', async () => {
    await openS1([u(), t({ ok: false, output: 'boom' }), r(), t(), a()])
    expect(seq()).toEqual(['0', 'S', '4'])
    expect(byTest('turn-text').text()).toBe('2 commands')
    expect(byTest('turn-failed').text()).toBe('· 1 failed')

    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', '2', '3', '4'])
    expect(allByTest('group-summary')).toHaveLength(0)
    expect(allByTest('group')).toHaveLength(0)
    for (const index of [1, 2, 3]) expect(inGroup(index)).toBe(false)
    // The failed card opens itself, as alone.
    const failed = wrapper.find('[data-index="1"] [data-test=tool]')
    expect(failed.attributes('data-state')).toBe('failed')
    expect(failed.find('[data-test=tool-body]').exists()).toBe(true)
    expect(wrapper.find('[data-index="3"] [data-test=tool-body]').exists()).toBe(false)

    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '4'])
  })

  it('other turns keep their group rows', async () => {
    const shut = () => {
      const rows = allByTest('group-summary')
      expect(rows.length).toBeGreaterThan(0)
      for (const row of rows) expect(row.attributes('aria-expanded')).toBe('false')
    }

    // Two groups.
    await openS1([u(), t(), t(), a('mid'), t(), t(), a('end')])
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', 'G1', '3', 'G4', '6'])
    shut()
    wrapper.unmount()

    // A group and text.
    sessionsState.sessions = null
    await openS1([u(), a('first'), t(), t(), a('end')])
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', 'G2', '4'])
    shut()
    wrapper.unmount()

    // A group and a request outside it.
    sessionsState.sessions = null
    await openS1([u(), r(), t(), t(), a()])
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', 'G2', '4'])
    shut()
    wrapper.unmount()

    // The running turn.
    sessionsState.sessions = null
    await openS1([u(), t(), t()], { state: 'running' }, { turnRunning: true })
    expect(seq()).toEqual(['0', 'G1'])
  })

  it('a turn that runs again keeps its group row', async () => {
    await openS1([u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2' })], { state: 'running' }, {
      turnRunning: false,
    })
    expect(byTest('turn').attributes('data-folded')).toBe('true')
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', '2'])

    // It runs again, with no new message: its group has its row again.
    await send(ev(6, 'turn_started'))
    expect(turnSummary().exists()).toBe(false)
    expect(seq()).toEqual(['0', 'G1'])
    await send(ev(7, 'tool_call', { toolCallId: 'c3', title: 'c', kind: 'execute', target: 'c' }))
    expect(byTest('group-summary').exists()).toBe(true)
    expect(byTest('group-text').text()).toBe('3 commands')
  })
})

describe('fold state', () => {
  /** Sets where the reader is (jsdom has no layout) and lets the conversation see it. */
  async function scrollTo(scrollTop: number) {
    const scroller = byTest('scroller').element as HTMLElement
    Object.defineProperty(scroller, 'scrollHeight', { value: 1000, configurable: true })
    Object.defineProperty(scroller, 'clientHeight', { value: 500, configurable: true })
    scroller.scrollTop = scrollTop
    await byTest('scroller').trigger('scroll')
    await settle()
  }
  const up = () => scrollTo(0)
  const down = () => scrollTo(500)
  /** The turn whose first item is `key`. */
  const turnAt = (key: number) => wrapper.find(`[data-test=turn][data-turn-key="${key}"]`)
  const foldedAt = (key: number) => turnAt(key).attributes('data-folded')

  /** A new turn with two tool calls, still running. */
  async function runTurn(seq: number, id: string) {
    await send(
      ev(seq, 'turn_started'),
      ev(seq + 1, 'user_message', { text: `turn ${id}` }),
      ev(seq + 2, 'tool_call', { toolCallId: `${id}1`, title: 'a', kind: 'execute', target: 'a' }),
      ev(seq + 3, 'tool_result', { toolCallId: `${id}1`, ok: true, output: 'x' }),
      ev(seq + 4, 'tool_call', { toolCallId: `${id}2`, title: 'b', kind: 'execute', target: 'b' }),
      ev(seq + 5, 'tool_result', { toolCallId: `${id}2`, ok: true, output: 'y' }),
    )
  }

  it('ending a turn while scrolled up waits', async () => {
    const running = { state: 'running' as const }
    await openS1([u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2' })], running, {
      turnRunning: true,
    })
    // At the bottom: folded as it ends.
    await send(ev(6, 'turn_ended', { reason: 'done' }))
    expect(foldedAt(0)).toBe('true')
    expect(turnAt(0).find('[data-test=turn-summary]').attributes('aria-expanded')).toBe('false')

    // Scrolled up: it stays open, with its summary row, and Jump to latest shows; back at the
    // bottom it folds.
    await runTurn(10, 'd')
    await up()
    await send(ev(16, 'turn_ended', { reason: 'done' }))
    expect(foldedAt(3)).toBe('false')
    expect(turnAt(3).find('[data-test=turn-summary]').attributes('aria-expanded')).toBe('true')
    expect(byTest('jump-latest').exists()).toBe(true)
    expect(wrapper.find('[data-index="4"]').exists()).toBe(false) // in the group, which is shut
    expect(turnAt(3).find('[data-test=group]').exists()).toBe(true)
    await down()
    expect(foldedAt(3)).toBe('true')

    // Scrolled up again: Jump to latest folds it.
    await runTurn(20, 'e')
    await up()
    await send(ev(26, 'turn_ended', { reason: 'done' }))
    expect(foldedAt(6)).toBe('false')
    await byTest('jump-latest').trigger('click')
    await settle()
    expect(foldedAt(6)).toBe('true')

    // Its summary row folds it too.
    await runTurn(30, 'f')
    await up()
    await send(ev(36, 'turn_ended', { reason: 'done' }))
    expect(foldedAt(9)).toBe('false')
    await turnAt(9).find('[data-test=turn-summary]').trigger('click')
    expect(foldedAt(9)).toBe('true')
    await down()

    // The session ends mid-turn: the same.
    await runTurn(40, 'g')
    await up()
    await send(ev(46, 'updated', sessionOf('S1', { state: 'ended' })))
    expect(byTest('ended').exists()).toBe(true)
    expect(foldedAt(12)).toBe('false')
    await down()
    expect(foldedAt(12)).toBe('true')
  })

  it('thinking stays while the fold waits', async () => {
    const thinking: Item = { type: 'thinking', text: 'Hmm.', messageId: 'm0' }
    const running = { state: 'running' as const }
    const toggles = () => allByTest('thinking-toggle')
    await openS1([u(), t({ toolCallId: 'c1' }), thinking], running, { turnRunning: true })
    expect(toggles()).toHaveLength(1)
    expect(toggles()[0].text()).toBe('Thinking…')

    // Scrolled up as it ends: the thinking stays until the reader is back at the bottom.
    await up()
    await send(ev(6, 'turn_ended', { reason: 'done' }))
    expect(foldedAt(0)).toBe('false')
    expect(toggles()).toHaveLength(1)
    expect(toggles()[0].text()).toBe('Thinking')
    await down()
    expect(foldedAt(0)).toBe('true')
    expect(toggles()).toHaveLength(0)
    await turnAt(0).find('[data-test=turn-summary]').trigger('click')
    expect(toggles()).toHaveLength(0)

    // A turn of thinking and an answer has no summary row, and so never folds: its thinking
    // goes all the same once the reader is back.
    await send(
      ev(10, 'turn_started'),
      ev(11, 'user_message', { text: 'again' }),
      ev(12, 'thinking', { messageId: 'm1', delta: 'Let me see.' }),
      ev(13, 'text', { messageId: 'm2', delta: 'Seen.' }),
    )
    await up()
    await send(ev(14, 'turn_ended', { reason: 'done' }))
    expect(turnAt(3).find('[data-test=turn-summary]').exists()).toBe(false)
    expect(toggles()).toHaveLength(1)
    await down()
    expect(toggles()).toHaveLength(0)
    expect(turnAt(3).text()).toContain('Seen.')
  })

  it('a re-read does not count as a turn ending', async () => {
    const running = { state: 'running' as const }
    await openS1([u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2' })], running, {
      turnRunning: true,
    })
    await up()
    // Read again (missed too much) while scrolled up; the turn ended meanwhile.
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: viewOf({ items: [u(), t(), t()], seq: 40 }, running),
    })
    await send({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    expect(foldedAt(0)).toBe('true')
  })

  it('fold state survives a re-read, not a switch', async () => {
    await openS1(ended9())
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1'), sessionOf('S2')], seq: 0, run: 'R' },
    })
    answer('GET /api/sessions/S2/items', {
      status: 200,
      body: { ...viewOf({ items: [u(), a()] }), session: sessionOf('S2') },
    })
    await turnSummary().trigger('click')
    await byTest('group-summary').trigger('click')
    const opened = ['0', 'S', '1', 'G2', '2', '3', '4', '5', '6', '7', '8']
    expect(seq()).toEqual(opened)
    const reads = () => calls.filter((c) => c.path === '/api/sessions/S1/items').length

    // Missed too much: read again, still open.
    const before = reads()
    await send({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    expect(reads()).toBe(before + 1)
    expect(seq()).toEqual(opened)

    // Resumed elsewhere: read again, still open.
    await send(ev(31, 'updated', sessionOf('S1', { state: 'running' })))
    expect(reads()).toBe(before + 2)
    expect(seq()).toEqual(opened)

    // Another session and back: folded again.
    await router.push('/sessions/S2')
    await settle()
    await router.push('/sessions/S1')
    await settle()
    expect(seq()).toEqual(['0', 'S', '7', '8'])
  })

  // A turn of one group (PRD-16): its group row stays until the turn has folded.
  const groupOpen = () => byTest('group-summary').attributes('aria-expanded')
  const turnSummaryAt = (key: number) => turnAt(key).find('[data-test=turn-summary]')

  /** A running turn of two calls with its group opened, ended while the reader is scrolled up. */
  async function endScrolledUp() {
    await openS1([u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2' })], { state: 'running' }, {
      turnRunning: true,
    })
    await byTest('group-summary').trigger('click')
    expect(groupOpen()).toBe('true')
    await up()
    await send(ev(6, 'turn_ended', { reason: 'done' }))
    expect(foldedAt(0)).toBe('false')
    expect(seq()).toEqual(['0', 'S', 'G1', '1', '2'])
    expect(groupOpen()).toBe('true')
  }

  it('a turn waiting to fold keeps its group row', async () => {
    await endScrolledUp()
    await down()
    expect(foldedAt(0)).toBe('true')
    await turnSummaryAt(0).trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', '2'])
    expect(allByTest('group-summary')).toHaveLength(0)
  })

  it('a turn folded before keeps its group row while the fold waits', async () => {
    await openS1([u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2' })], { state: 'running' }, {
      turnRunning: false,
    })
    expect(foldedAt(0)).toBe('true')
    // It runs again with no new message, and ends while the reader is scrolled up.
    await send(ev(6, 'turn_started'))
    expect(seq()).toEqual(['0', 'G1'])
    await byTest('group-summary').trigger('click')
    await up()
    await send(ev(7, 'turn_ended', { reason: 'done' }))
    expect(foldedAt(0)).toBe('false')
    expect(seq()).toEqual(['0', 'S', 'G1', '1', '2'])
    expect(groupOpen()).toBe('true')
    await down()
    expect(foldedAt(0)).toBe('true')
    await turnSummaryAt(0).trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', '2'])
    expect(allByTest('group-summary')).toHaveLength(0)
  })

  /** `endScrolledUp`, then search opens the turn and the reader comes back down. */
  async function revealedNeverFolded() {
    await endScrolledUp()
    await foldControl().reveal(1)
    await down()
    expect(foldedAt(0)).toBe('false')
    expect(seq()).toEqual(['0', 'S', 'G1', '1', '2'])
  }

  it('a turn never folded keeps its group row', async () => {
    await revealedNeverFolded()
    // The reader folds it and opens it again.
    await turnSummaryAt(0).trigger('click')
    expect(foldedAt(0)).toBe('true')
    await turnSummaryAt(0).trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', '2'])
    expect(allByTest('group-summary')).toHaveLength(0)
  })

  it('a switch flattens a turn never folded', async () => {
    await revealedNeverFolded()
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: viewOf({ items: [u(), t(), t()], seq: 40 }, { state: 'running' }),
    })
    answer('GET /api/sessions', {
      status: 200,
      body: { sessions: [sessionOf('S1', { state: 'running' }), sessionOf('S2')], seq: 0, run: 'R' },
    })
    answer('GET /api/sessions/S2/items', {
      status: 200,
      body: { ...viewOf({ items: [u(), a()] }), session: sessionOf('S2') },
    })
    // Read again: the same.
    await send({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    expect(seq()).toEqual(['0', 'S', 'G1', '1', '2'])

    // Another session and back: folded, and opened it shows the cards.
    await router.push('/sessions/S2')
    await settle()
    await router.push('/sessions/S1')
    await settle()
    expect(seq()).toEqual(['0', 'S'])
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '1', '2'])
    expect(allByTest('group-summary')).toHaveLength(0)
  })
})

describe('fold control', () => {
  it('reveal opens a turn of one group', async () => {
    await openS1([u(), t(), r(), t(), a()])
    const fold = foldControl()
    expect(fold.elementOf(2)).toBeNull()
    await fold.reveal(2)
    expect(turnSummary().attributes('aria-expanded')).toBe('true')
    const element = fold.elementOf(2)
    expect(element).not.toBeNull()
    expect(element!.closest('[data-test=group]')).toBeNull()
    expect(seq()).toEqual(['0', 'S', '1', '2', '3', '4'])
  })

  it('fold control reveals an item', async () => {
    // [u0, a1, t2, t3, a4, t5(failed), t6, a7, a8]: 5 is in the group 5–6, which fails.
    await openS1([
      u(),
      a(),
      t(),
      t(),
      a(),
      t({ ok: false, output: 'boom' }),
      t(),
      a('answer'),
      a('more'),
    ])
    const view = wrapper.findComponent(ConversationView)
    // Only the test reaches into Vue's internals for it; the app injects it.
    const provides = (view.vm.$ as unknown as { provides: Record<symbol, FoldControl> }).provides
    const fold = provides[foldControlKey as symbol]!

    expect(fold.elementOf(5)).toBeNull()
    await fold.reveal(5)
    expect(turnSummary().attributes('aria-expanded')).toBe('true')
    const group = wrapper.find('[data-test=group][data-group-key="5"]')
    expect(group.find('[data-test=group-summary]').attributes('aria-expanded')).toBe('true')
    // The other group stays shut.
    const other = wrapper.find('[data-test=group][data-group-key="2"]')
    expect(other.find('[data-test=group-summary]').attributes('aria-expanded')).toBe('false')
    const element = fold.elementOf(5)!
    expect(element).toBe(wrapper.find('[data-index="5"]').element)
    expect(element.getAttribute('data-index')).toBe('5')
    // The card itself is not opened (a failed one opens itself, as always).
    const six = fold.elementOf(6)!
    expect(six.querySelector('[data-test=tool]')!.getAttribute('data-state')).toBe('done')
    expect(six.querySelector('[data-test=tool-body]')).toBeNull()
    await fold.reveal(6)
    expect(six.querySelector('[data-test=tool-body]')).toBeNull()

    // Something already visible: nothing changes.
    const before = seq()
    await fold.reveal(7)
    await fold.reveal(0)
    expect(seq()).toEqual(before)
    // Out of range: nothing, no error.
    await fold.reveal(99)
    expect(seq()).toEqual(before)

    // As if the reader had opened it: the summary row folds it again.
    await turnSummary().trigger('click')
    expect(seq()).toEqual(['0', 'S', '7', '8'])
    expect(fold.elementOf(5)).toBeNull()
  })
})

const th = (text = 'Let me think.'): Item => ({ type: 'thinking', text, messageId: 'm0' })

describe('thinking', () => {
  const toggles = () => allByTest('thinking-toggle')

  it('thinking streams in place', async () => {
    await openS1([u()], { state: 'running' }, { turnRunning: true })
    expect(toggles()).toHaveLength(0)

    await send(ev(6, 'thinking', { messageId: 'm1', delta: 'A' }))
    expect(toggles()).toHaveLength(1)
    const row = toggles()[0]
    expect(row.text()).toBe('Thinking…')
    expect(row.attributes('aria-expanded')).toBe('false')
    expect(byTest('thinking-text').exists()).toBe(false)
    await row.trigger('click')

    // More of it: the same row, still open, grown.
    await send(ev(7, 'thinking', { messageId: 'm1', delta: 'B' }))
    expect(toggles()).toHaveLength(1)
    expect(toggles()[0].element).toBe(row.element)
    expect(row.attributes('aria-expanded')).toBe('true')
    expect(byTest('thinking-text').element.textContent).toBe('AB')

    // The answer starts: the thinking is done.
    await send(ev(8, 'text', { messageId: 'm2', delta: 'Done.' }))
    expect(toggles()[0].element).toBe(row.element)
    expect(row.text()).toBe('Thinking')
  })

  it('thinking goes once the turn folds', async () => {
    await openS1([u(), t(), th(), t(), th()], { state: 'running' }, { turnRunning: true })
    expect(seq()).toEqual(['0', 'G1', '4'])
    expect(wrapper.find('[data-index="4"] [data-test=thinking-toggle]').text()).toBe(
      'Thinking…',
    )
    // In the group, opened: between the two calls.
    await byTest('group-summary').trigger('click')
    expect(seq()).toEqual(['0', 'G1', '1', '2', '3', '4'])
    expect(wrapper.find('[data-index="2"] [data-test=thinking-toggle]').text()).toBe('Thinking')

    // Ended with the reader at the bottom: folded; opened, its one group is drawn as plain rows,
    // and the thinking is gone.
    await send(ev(6, 'turn_ended', { reason: 'done' }))
    expect(turnSummary().attributes('aria-expanded')).toBe('false')
    expect(byTest('turn-text').text()).toBe('2 commands')
    await turnSummary().trigger('click')
    expect(allByTest('group-summary')).toHaveLength(0)
    expect(seq()).toEqual(['0', 'S', '1', '3'])
    expect(toggles()).toHaveLength(0)
    wrapper.unmount()

    // Read when not running: no thinking, and no summary row for it.
    sessionsState.sessions = null
    await openS1([u(), th(), a('The answer.')])
    expect(turnSummary().exists()).toBe(false)
    expect(toggles()).toHaveLength(0)
    expect(seq()).toEqual(['0', '2'])
    expect(wrapper.find('[data-index="2"]').text()).toBe('The answer.')
  })
})
