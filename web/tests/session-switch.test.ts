// Switching conversations shows them from the cache: nothing is cleared and nothing is read
// again (PRD-14).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Item, Session } from '../src/api'
import { markShown, openConversation } from '../src/conversations'
import { RECONNECT_MS } from '../src/events'
import { resetSessions, sessionsState } from '../src/sessions'
import {
  answer,
  calls,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

vi.mock('../src/conversations', async (importOriginal) => {
  const m = await importOriginal<typeof import('../src/conversations')>()
  return { ...m, markShown: vi.fn(m.markShown) }
})

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
  vi.mocked(markShown).mockClear()
})

afterEach(() => {
  vi.useRealTimers()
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

/** What `GET /api/sessions/<id>/items` answers. */
const viewOf = (id: string, over: Record<string, unknown> = {}, session: Partial<Session> = {}) => ({
  items: [],
  unavailable: false,
  session: sessionOf(id, { state: 'running', ...session }),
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
/** Answers `GET /api/sessions/<id>/items` with these items. */
const items = (id: string, list: Item[], over: Record<string, unknown> = {}, session: Partial<Session> = {}) =>
  answer(`GET /api/sessions/${id}/items`, {
    status: 200,
    body: viewOf(id, { items: list, ...over }, session),
  })
/** Signed in with these sessions on the list and `path` open, the events connected. */
async function openWith(path: string, sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  await open(path)
  lastSocket().serverOpen()
  lastSocket().serverSend(hello)
  await settle()
}
const hello = { machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } }
const ev = (seq: number, type: string, data: unknown = {}, id = 'S1') => ({
  machine: 'local',
  seq,
  type: `session.${type}`,
  session: id,
  data,
})
async function send(...events: unknown[]) {
  for (const e of events) lastSocket().serverSend(e)
  await settle()
}
async function go(path: string) {
  await router.push(path)
  await settle()
}
const reads = (id: string) => calls.filter((c) => c.path === `/api/sessions/${id}/items`).length
const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const shownText = () => byTest('items').text()
/** Records whether "Reading the conversation…" is put on the page from now on. */
function watchReading() {
  let seen = false
  const observer = new MutationObserver((records) => {
    for (const r of records) {
      for (const n of r.addedNodes) {
        if (
          n instanceof Element &&
          (n.matches('[data-test=items-loading]') || n.querySelector('[data-test=items-loading]'))
        ) {
          seen = true
        }
      }
    }
  })
  observer.observe(document.body, { childList: true, subtree: true })
  return () => {
    observer.disconnect()
    return seen
  }
}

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

const running = (id: string) => sessionOf(id, { state: 'running' })
const ended = (id: string) => sessionOf(id, { state: 'ended' })

describe('showing from the cache (I1)', () => {
  it('a live conversation shows at once', async () => {
    items('S1', [u('one')])
    items('S2', [u('two')])
    await openWith('/sessions/S1', [running('S1'), running('S2')])
    // Loaded ahead.
    expect(reads('S2')).toBe(1)
    const stop = watchReading()
    await go('/sessions/S2')
    expect(stop()).toBe(false)
    expect(shownText()).toContain('two')
    expect(shownText()).not.toContain('one')
    expect(reads('S2')).toBe(1)
  })

  it('quick switches show the last one', async () => {
    items('S1', [u('one')], {}, { state: 'ended' })
    const s2 = later()
    const s3 = later()
    const s4 = later()
    answer('GET /api/sessions/S2/items', s2.reply)
    answer('GET /api/sessions/S3/items', s3.reply)
    answer('GET /api/sessions/S4/items', s4.reply)
    await openWith('/sessions/S1', [ended('S1'), ended('S2'), ended('S3'), ended('S4')])
    await go('/sessions/S2')
    expect(byTest('items-loading').exists()).toBe(true)
    const stop = watchReading()
    await go('/sessions/S1')
    expect(stop()).toBe(false)
    expect(byTest('items-loading').exists()).toBe(false)
    expect(shownText()).toContain('one')
    s2.give({ status: 200, body: viewOf('S2', { items: [u('two')] }, { state: 'ended' }) })
    await settle()
    expect(shownText()).toContain('one')
    expect(shownText()).not.toContain('two')
    expect(vi.mocked(markShown)).not.toHaveBeenCalledWith('S2')
    expect(vi.mocked(markShown)).toHaveBeenCalledWith('S1')

    // Neither read yet: the one answered first is not the one shown.
    await go('/sessions/S3')
    await go('/sessions/S4')
    s4.give({ status: 200, body: viewOf('S4', { items: [u('four')] }, { state: 'ended' }) })
    await settle()
    s3.give({ status: 200, body: viewOf('S3', { items: [u('three')] }, { state: 'ended' }) })
    await settle()
    expect(shownText()).toContain('four')
    expect(shownText()).not.toContain('three')
  })

  it('an ended conversation seen before shows at once', async () => {
    items('S1', [u('one')], {}, { state: 'ended' })
    items('S2', [u('two')], {}, { state: 'ended' })
    await openWith('/sessions/S1', [ended('S1'), ended('S2')])
    await go('/sessions/S2')
    const before = reads('S1')
    const stop = watchReading()
    await go('/sessions/S1')
    expect(stop()).toBe(false)
    expect(shownText()).toContain('one')
    expect(reads('S1')).toBe(before)
  })

  it('a conversation shows while the connection is down and catches up', async () => {
    items('S1', [u('one')])
    items('S2', [u('two')], {}, { state: 'ended' })
    await openWith('/sessions/S1', [running('S1'), ended('S2')])
    await go('/sessions/S2')
    lastSocket().serverClose(1006)
    await settle()
    items('S1', [u('one'), a('later')], { seq: 40 })
    const stop = watchReading()
    await go('/sessions/S1')
    expect(shownText()).toContain('one')
    expect(byTest('reconnecting').exists()).toBe(true)

    // Connected again; what was missed cannot be given: read again in the background.
    await new Promise((r) => setTimeout(r, RECONNECT_MS + 50))
    await settle()
    lastSocket().serverOpen()
    lastSocket().serverSend(hello)
    await send({ machine: 'local', seq: 50, type: 'resync', session: null, data: {} })
    expect(shownText()).toContain('later')
    expect(stop()).toBe(false)
  })

  it('reading again keeps the conversation on screen', async () => {
    // A resync: what the reader opened and where they are stay.
    const list = [u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2' }), a(), u('next')]
    items('S1', list)
    await openWith('/sessions/S1', [running('S1')])
    await byTest('turn-summary').trigger('click')
    expect(byTest('turn-summary').attributes('aria-expanded')).toBe('true')
    const scroller = byTest('scroller').element as HTMLElement
    Object.defineProperty(scroller, 'scrollHeight', { value: 1000, configurable: true })
    Object.defineProperty(scroller, 'clientHeight', { value: 500, configurable: true })
    scroller.scrollTop = 0
    await byTest('scroller').trigger('scroll')
    await settle()
    const scroll = vi.fn()
    scroller.scrollTo = scroll as never
    const held = later()
    answer('GET /api/sessions/S1/items', held.reply)
    const stop = watchReading()
    await send({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    expect(byTest('items').exists()).toBe(true)
    expect(byTest('turn-summary').attributes('aria-expanded')).toBe('true')
    held.give({ status: 200, body: viewOf('S1', { items: list, seq: 40 }) })
    await settle()
    expect(byTest('turn-summary').attributes('aria-expanded')).toBe('true')
    expect(scroll).not.toHaveBeenCalled()
    expect(stop()).toBe(false)
    wrapper.unmount()

    // Resume: the conversation stays while it is read again.
    resetSessions()
    sessionsState.sessions = null
    items('S1', [u('before')], {}, { state: 'ended' })
    answer('POST /api/sessions/S1/resume', { status: 200, body: running('S1') })
    await openWith('/sessions/S1', [ended('S1')])
    const resumed = later()
    answer('GET /api/sessions/S1/items', resumed.reply)
    const stop2 = watchReading()
    await byTest('resume').trigger('click')
    await settle()
    expect(shownText()).toContain('before')
    resumed.give({ status: 200, body: viewOf('S1', { items: [u('before')], seq: 20 }) })
    await settle()
    expect(byTest('chat-input').exists()).toBe(true)
    expect(stop2()).toBe(false)
  })

  it('a conversation started elsewhere is loaded before it is shown', async () => {
    items('S1', [u('one')])
    await openWith('/sessions/S1', [running('S1')])
    items('S3', [u('three')])
    await send(ev(9, 'added', running('S3'), 'S3'))
    expect(reads('S3')).toBe(1)
    const stop = watchReading()
    await go('/sessions/S3')
    expect(stop()).toBe(false)
    expect(shownText()).toContain('three')
  })

  it('what happened while away shows on coming back', async () => {
    items('S1', [u('one')])
    items('S2', [u('two')], {}, { state: 'ended' })
    await openWith('/sessions/S1', [running('S1'), ended('S2')])

    // Ended elsewhere.
    await go('/sessions/S2')
    await send(ev(10, 'updated', ended('S1')))
    await go('/sessions/S1')
    expect(byTest('ended').exists()).toBe(true)
    expect(byTest('chat-input').exists()).toBe(false)

    // Resumed elsewhere.
    await go('/sessions/S2')
    items('S1', [u('one'), u('resumed')], { seq: 30 })
    await send(ev(20, 'updated', running('S1')))
    await go('/sessions/S1')
    expect(byTest('chat-input').exists()).toBe(true)
    expect(shownText()).toContain('resumed')
    expect(byTest('resumed-notice').exists()).toBe(false)

    // Removed elsewhere.
    await go('/sessions/S2')
    await send(ev(40, 'removed', {}, 'S1'))
    expect(sessionsState.sessions!.some((s) => s.id === 'S1')).toBe(false)
  })

  it('signing out forgets the conversations', async () => {
    items('S1', [u('one')])
    await openWith('/sessions/S1', [running('S1')])
    expect(shownText()).toContain('one')
    // As `watchSignIn` does on signing out.
    resetSessions()
    expect(openConversation('S1').status).toBe('loading')
  })
})

describe('the place and the open turns (I2)', () => {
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
  const r = (): Item =>
    ({ type: 'request', kind: 'permission', title: 'Allow?', label: 'Allow' }) as Item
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

  it('opened turns and groups stay across a switch', async () => {
    items('S1', ended9(), {}, { state: 'ended' })
    items('S2', [u(), a()], {}, { state: 'ended' })
    await openWith('/sessions/S1', [ended('S1'), ended('S2')])
    await byTest('turn-summary').trigger('click')
    await byTest('group-summary').trigger('click')
    const opened = seq()
    expect(opened).toEqual(['0', 'S', '1', 'G2', '2', '3', '4', '5', '6', '7', '8'])
    await go('/sessions/S2')
    await go('/sessions/S1')
    expect(seq()).toEqual(opened)
  })

  /** S1 with a turn running and S2 ended; S1 shown with the reader where `place` puts them. */
  async function leaveRunning(place: () => Promise<void>) {
    items('S1', [u(), t({ toolCallId: 'c1' }), t({ toolCallId: 'c2' })], { turnRunning: true })
    items('S2', [u(), a()], {}, { state: 'ended' })
    await openWith('/sessions/S1', [running('S1'), ended('S2')])
    expect(foldedAt(0)).toBe('false')
    await place()
    await go('/sessions/S2')
    // The turn ends while the reader is away.
    await send(ev(6, 'turn_ended', { reason: 'done' }))
    await go('/sessions/S1')
  }

  it('a turn that ended while away waits for the reader', async () => {
    await leaveRunning(up)
    expect(foldedAt(0)).toBe('false')
    await down()
    expect(foldedAt(0)).toBe('true')
  })

  it('a turn that ended while away folds when the reader was at the bottom', async () => {
    await leaveRunning(down)
    expect(foldedAt(0)).toBe('true')
  })
})
