// Find in the conversation (PRD-11): Ctrl+F opens the conversation's own find bar where it
// should and nowhere else, the bar steps through matches, keeps its state across reads, and
// going to a folded match opens its turn and group.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Item, Session } from '../src/api'
import { sessionsState } from '../src/sessions'
import { openAgentSettings } from '../src/ui'
import {
  answer,
  lastSocket,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

// Taken away after each test: a field outside the conversation, a pretended Mac.
const cleanups: (() => void)[] = []
afterEach(() => {
  for (const undo of cleanups.splice(0).reverse()) undo()
  vi.restoreAllMocks()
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

/** What `GET /api/sessions/{id}/items` answers. */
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

/**
 * Signed in with S1 open (running unless `session` says otherwise), S2 on the list too, the
 * events connected. `items` is what S1's items answer: a view, or 'pending' while it is read.
 */
async function openS1(
  items: Item[] | 'pending',
  over: Record<string, unknown> = {},
  session: Partial<Session> = { state: 'running' },
  path = '/sessions/S1',
) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/agents', { status: 200, body: { agents: [agent] } })
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1', session), sessionOf('S2', session)], seq: 0, run: 'R' },
  })
  answer(
    'GET /api/sessions/S1/items',
    items === 'pending'
      ? 'pending'
      : { status: 200, body: viewOf('S1', { items, ...over }, session) },
  )
  answer('GET /api/sessions/S2/items', {
    status: 200,
    body: viewOf('S2', { items: [{ type: 'user', text: 'needle elsewhere' }] }, session),
  })
  await open(path)
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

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
const bar = () => byTest('find-bar')
const field = () => document.querySelector<HTMLInputElement>('[data-test=find-input]')
const count = () => byTest('find-count').text()

/** Presses a key on `target` (the window unless given); answers whether the page took it. */
async function press(init: KeyboardEventInit, target: EventTarget = window): Promise<boolean> {
  const e = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init })
  target.dispatchEvent(e)
  await settle()
  return e.defaultPrevented
}
const ctrlF = (target?: EventTarget, init: KeyboardEventInit = {}) =>
  press({ key: 'f', ctrlKey: true, ...init }, target)

/** Types `text` into the find field. */
async function type(text: string) {
  const input = field()!
  input.value = text
  input.dispatchEvent(new Event('input'))
  await settle()
}
const enter = (shiftKey = false) => press({ key: 'Enter', shiftKey }, field()!)

/** A field outside the conversation, focused. */
function outsideInput(): HTMLInputElement {
  const input = document.createElement('input')
  document.body.appendChild(input)
  input.focus()
  cleanups.push(() => input.remove())
  return input
}

/** Makes this browser look like a Mac until the test ends. */
function pretendMac() {
  Object.defineProperty(navigator, 'platform', { value: 'MacIntel', configurable: true })
  Object.defineProperty(navigator, 'userAgentData', { value: undefined, configurable: true })
  cleanups.push(() => {
    delete (navigator as { platform?: string }).platform
    delete (navigator as { userAgentData?: unknown }).userAgentData
  })
}

/** A Highlight API stand-in (jsdom has none): highlights by name, each with its ranges. */
function fakeHighlights() {
  const highlights = new Map<string, { ranges: Range[]; priority: number }>()
  class FakeHighlight {
    ranges: Range[]
    priority = 0
    constructor(...ranges: Range[]) {
      this.ranges = ranges
    }
  }
  vi.stubGlobal('Highlight', FakeHighlight)
  vi.stubGlobal('CSS', { highlights })
  return highlights
}

const u = (text: string): Item => ({ type: 'user', text })
const a = (text: string): Item => ({ type: 'assistant', text })
const t = (target: string, over: Record<string, unknown> = {}): Item =>
  ({
    type: 'tool',
    title: target,
    ok: true,
    kind: 'execute',
    target,
    input: null,
    output: 'fine',
    diff: null,
    truncated: false,
    ...over,
  }) as Item

describe('Ctrl+F', () => {
  it('ctrl+f opens the find bar only where it should', async () => {
    await openS1([u('find me'), a('found')])

    // Focus on the page: taken, the bar opens with the focus in its field.
    expect(document.activeElement).toBe(document.body)
    expect(await ctrlF()).toBe(true)
    expect(bar().exists()).toBe(true)
    expect(document.activeElement).toBe(field())
    expect(field()!.placeholder).toBe('Find')
    await press({ key: 'Escape' }, field()!)
    expect(bar().exists()).toBe(false)

    // In the composer's field: taken too.
    const composer = document.getElementById('chat-input')!
    composer.focus()
    expect(await ctrlF(composer)).toBe(true)
    expect(bar().exists()).toBe(true)
    await press({ key: 'Escape' }, field()!)

    // After clicking the conversation's text: taken.
    await byTest('item-text').trigger('click')
    expect(await ctrlF(document.activeElement ?? undefined)).toBe(true)
    expect(bar().exists()).toBe(true)
    await press({ key: 'Escape' }, field()!)

    // In a field outside the conversation: the browser's.
    const outside = outsideInput()
    expect(await ctrlF(outside)).toBe(false)
    expect(bar().exists()).toBe(false)
    outside.blur()

    // Other keys held, a composition, Cmd on a PC: the browser's.
    for (const init of [{ altKey: true }, { shiftKey: true }, { isComposing: true }]) {
      expect(await ctrlF(window, init), JSON.stringify(init)).toBe(false)
    }
    expect(await press({ key: 'f', metaKey: true })).toBe(false)
    expect(await press({ key: 'f', metaKey: true, ctrlKey: true })).toBe(false)
    expect(bar().exists()).toBe(false)

    // The ⋯ panel is on the page but closed: still taken.
    expect(document.querySelector('[role=dialog]')).not.toBeNull()
    expect(await ctrlF()).toBe(true)
    expect(bar().exists()).toBe(true)
    await press({ key: 'Escape' }, field()!)

    // A dialog open: the browser's.
    openAgentSettings()
    await settle()
    expect(document.querySelector('dialog[open]')).not.toBeNull()
    expect(await ctrlF()).toBe(false)
    expect(bar().exists()).toBe(false)
  })

  it('cmd+f on a mac', async () => {
    pretendMac()
    await openS1([u('find me')])
    expect(await ctrlF()).toBe(false)
    expect(await press({ key: 'f', metaKey: true, ctrlKey: true })).toBe(false)
    expect(bar().exists()).toBe(false)
    expect(await press({ key: 'F', metaKey: true })).toBe(true)
    expect(bar().exists()).toBe(true)
  })

  it('no conversation open: the browser keeps it', async () => {
    await openS1([u('find me')], {}, { state: 'running' }, '/')
    expect(byTest('conversation').exists()).toBe(false)
    expect(await ctrlF()).toBe(false)
    expect(bar().exists()).toBe(false)
  })

  it('pressed again: the field takes the focus with its query selected', async () => {
    await openS1([u('find me')])
    await ctrlF()
    await type('find')
    field()!.blur()
    expect(await ctrlF()).toBe(true)
    expect(document.activeElement).toBe(field())
    expect([field()!.selectionStart, field()!.selectionEnd]).toEqual([0, 4])
  })
})

describe('the find bar', () => {
  it('find bar steps through matches', async () => {
    const highlights = fakeHighlights()
    await openS1([u('a needle'), a('no match here'), u('needle and NEEDLE')])
    await ctrlF()
    // An empty query: no count.
    expect(byTest('find-count').exists()).toBe(false)

    await type('needle')
    expect(count()).toBe('1/3')
    expect(highlights.get('find-all')?.ranges).toHaveLength(3)
    const now = highlights.get('find-current')!
    expect(now.ranges).toHaveLength(1)
    expect(now.ranges[0]!.toString()).toBe('needle')
    expect(now.ranges[0]!.startContainer.parentElement?.closest('[data-index]')?.getAttribute('data-index')).toBe('0')

    await type('haystack')
    expect(count()).toBe('No results')
    expect(highlights.get('find-all')?.ranges).toHaveLength(0)
    expect(highlights.has('find-current')).toBe(false)

    await type('needle')
    expect(await enter()).toBe(true)
    expect(count()).toBe('2/3')
    await enter(true)
    expect(count()).toBe('1/3')

    // The buttons do the same.
    const prev = byTest('find-prev')
    const next = byTest('find-next')
    const close = byTest('find-close')
    expect(prev.attributes('aria-label')).toBe('Previous match')
    expect(next.attributes('aria-label')).toBe('Next match')
    expect(close.attributes('aria-label')).toBe('Close search')
    await next.trigger('click')
    await settle()
    expect(count()).toBe('2/3')
    await next.trigger('click')
    await settle()
    expect(count()).toBe('3/3')
    expect(highlights.get('find-current')!.ranges[0]!.toString()).toBe('NEEDLE')
    // Round from the last to the first, and back.
    await enter()
    expect(count()).toBe('1/3')
    await prev.trigger('click')
    await settle()
    expect(count()).toBe('3/3')

    // Escape: closed, highlights gone; the close button too.
    await press({ key: 'Escape' }, field()!)
    expect(bar().exists()).toBe(false)
    expect(highlights.has('find-all')).toBe(false)
    expect(highlights.has('find-current')).toBe(false)
    await ctrlF()
    expect(field()!.value).toBe('needle')
    expect(highlights.get('find-all')?.ranges).toHaveLength(3)
    await byTest('find-close').trigger('click')
    await settle()
    expect(bar().exists()).toBe(false)
    expect(highlights.size).toBe(0)
  })

  it('find bar state across reads and switches', async () => {
    // Still being read: opens, No results.
    await openS1('pending')
    expect(byTest('items-loading').exists()).toBe(true)
    expect(await ctrlF()).toBe(true)
    expect(count()).toBe('No results')
    await type('x')
    expect(count()).toBe('No results')
  })

  it('unreadable or empty: No results', async () => {
    await openS1([], { unavailable: true })
    await ctrlF()
    expect(count()).toBe('No results')
    wrapper.unmount()

    await openS1([])
    await ctrlF()
    expect(count()).toBe('No results')
  })

  it('new matches while it runs, reads and switches', async () => {
    const scroll = vi.spyOn(Element.prototype, 'scrollIntoView')
    await openS1([u('needle one'), a('needle two')], { turnRunning: true, seq: 5 })
    await ctrlF()
    await type('needle')
    await enter()
    expect(count()).toBe('2/2')
    expect(scroll).toHaveBeenCalledTimes(2)

    // The answer streams on with the word in it: one more, the current one and i stay, no scroll.
    await send(ev(6, 'text', { messageId: 'm2', delta: ' and a needle three' }))
    expect(count()).toBe('2/3')
    await send(ev(7, 'text', { messageId: 'm3', delta: 'needle four' }))
    expect(count()).toBe('2/4')
    expect(scroll).toHaveBeenCalledTimes(2)

    // Read again after missing events: still open, same query, same match.
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: viewOf('S1', {
        items: [u('needle one'), a('needle two and a needle three'), a('needle four')],
        seq: 30,
        turnRunning: true,
      }),
    })
    await send({ machine: 'local', seq: 30, type: 'resync', session: null, data: {} })
    expect(bar().exists()).toBe(true)
    expect(field()!.value).toBe('needle')
    expect(count()).toBe('2/4')
    expect(scroll).toHaveBeenCalledTimes(2)

    // Another session: closed, and the query is gone.
    await router.push('/sessions/S2')
    await settle()
    expect(bar().exists()).toBe(false)
    await ctrlF()
    expect(field()!.value).toBe('')
    expect(byTest('find-count').exists()).toBe(false)
  })

  it('read again when resumed elsewhere: kept', async () => {
    await openS1([u('needle one'), u('needle two')], {}, { state: 'ended' })
    await ctrlF()
    await type('needle')
    await enter()
    expect(count()).toBe('2/2')
    answer('GET /api/sessions/S1/items', {
      status: 200,
      body: viewOf('S1', { items: [u('needle one'), u('needle two'), a('needle')], seq: 40 }),
    })
    // Resumed elsewhere: the conversation is read again.
    await send(ev(31, 'updated', sessionOf('S1', { state: 'running' })))
    expect(bar().exists()).toBe(true)
    expect(field()!.value).toBe('needle')
    expect(count()).toBe('2/3')
  })
})

describe('going to a match', () => {
  it('jumping reveals folded matches', async () => {
    const scroll = vi.spyOn(Element.prototype, 'scrollIntoView')
    // An ended turn: folded, its two tool calls a group.
    await openS1(
      [u('go'), a('thinking'), t('cargo build'), t('grep needle src'), a('done')],
      {},
      { state: 'ended' },
    )
    const turn = () => byTest('turn')
    expect(turn().attributes('data-folded')).toBe('true')
    expect(byTest('tool').exists()).toBe(false)

    await ctrlF()
    await type('needle')
    expect(count()).toBe('1/1')
    expect(turn().attributes('data-folded')).toBe('false')
    expect(byTest('group-summary').attributes('aria-expanded')).toBe('true')
    const target = wrapper.find('[data-index="3"] [data-test=tool-target]')
    expect(target.text()).toBe('grep needle src')
    expect(scroll).toHaveBeenCalledTimes(1)
    expect(scroll).toHaveBeenCalledWith({ block: 'center' })
    expect(scroll.mock.instances[0]).toBe(target.element)

    // Closing the search leaves them open.
    await press({ key: 'Escape' }, field()!)
    expect(turn().attributes('data-folded')).toBe('false')
    expect(byTest('group-summary').attributes('aria-expanded')).toBe('true')
  })
})
