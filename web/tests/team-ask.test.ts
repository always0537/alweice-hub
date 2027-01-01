import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { DOMWrapper } from '@vue/test-utils'
import type { Ask, MachineView, Request, Session, ToolItem } from '../src/api'
import { segmentElements, segmentsOf } from '../src/components/conversation/find'
import { sessionsState } from '../src/sessions'
import {
  answer,
  calls,
  error,
  lastSocket,
  LAUNCH,
  later,
  open,
  sessionOf,
  setTouchPrimary,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { machine } from './project-plugins-helpers'

useFakeCore()

beforeEach(() => {
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

const push: Request = {
  requestId: 'g1-q2',
  kind: 'permission',
  title: 'git push',
  body: null,
  options: [
    { id: 'allow', label: 'Allow once' },
    { id: 'deny', label: 'Deny' },
  ],
}
const colour: Request = {
  ...push,
  kind: 'question',
  title: 'Questions',
  options: [],
  questions: [
    { id: '0', text: 'Which colour?', multi: false, options: [{ id: '1', label: 'Blue' }] },
  ],
}
const askOf = (over: Partial<Ask> = {}): Ask => ({
  requestId: 'g1-q2',
  to: 'user',
  by: 'lead',
  note: 'This deletes data. Is that OK?',
  request: push,
  outcome: null,
  ...over,
})
const workerOf = (asks: Ask[], over: Partial<Session> = {}) =>
  sessionOf('W1', {
    title: 'Fix tests',
    state: 'waiting',
    lead: { session: 'S1', hub: 'H1', title: 'Ship v1', machine: 'OFFICE-PC' },
    asks,
    ...over,
  })
const askUser: ToolItem = {
  type: 'tool',
  title: 'ask_user',
  ok: true,
  toolCallId: 't1',
  kind: 'team',
  target: 'ask_user',
  input: JSON.stringify({
    worker: 'W1',
    request: 'g1-q2',
    note: 'This deletes data. Is that OK?',
    title: 'rm -rf, as the lead words it',
  }),
}
const viewOf = (session: Session, over: object = {}) => ({
  status: 200,
  body: {
    items: [],
    unavailable: false,
    session,
    pending: [],
    queued: [],
    turnRunning: false,
    seq: 5,
    model: null,
    mode: null,
    models: [],
    modes: [],
    ...over,
  },
})

const lead = sessionOf('S1', { title: 'Ship v1', state: 'running' })
const LOCAL = '/api/sessions/W1/requests/g1-q2'
const REMOTE = `/api/machines/a${LOCAL}`
const listOf = (sessions: Session[], over: object = {}) => ({
  status: 200,
  body: { sessions, seq: 0, run: 'R', ...over },
})

interface Page {
  worker?: Session | null
  remote?: Session
  box?: Partial<MachineView>
  offline?: boolean
  tool?: Partial<ToolItem>
}

async function openLead({ worker = null, remote, box, offline, tool }: Page) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', listOf(worker ? [lead, worker] : [lead]))
  if (remote) {
    const machines = [machine('a', { name: 'dev-box', features: ['request-replies'], ...box })]
    answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
    answer('GET /api/machines/a/api/sessions', listOf([remote], { offline }))
    answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/launches', { status: 200, body: { owners: [LAUNCH] } })
  }
  const items = [{ type: 'user', text: 'Go' }, { ...askUser, ...tool }]
  answer('GET /api/sessions/S1/items', viewOf(lead, { items }))
  await open('/sessions/S1')
  lastSocket().serverOpen()
  await tell({ type: 'hello', data: { run: 'R', machines: remote ? { a: 'R' } : {} } })
}

let seq = 100
async function tell(event: object) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, session: null, ...event })
  await settle()
}
const asksAre = (asks: Ask[], on = 'local') =>
  tell({ machine: on, type: 'session.patch', session: 'W1', data: { asks } })

const find = (name: string) => wrapper.find(`[data-test=${name}]`)
const inTool = () => wrapper.find('[data-item=tool]')
const above = () => find('handed-open')
const cards = () => [inTool(), above()]
const part = (card: DOMWrapper<Element>, name: string) => card.find(`[data-test=${name}]`)
const options = () => wrapper.findAll<HTMLButtonElement>('[data-test=request-option]')
const isOff = (card: DOMWrapper<Element>) =>
  card.findAll('[data-test=request-option]').every((o) => o.attributes('disabled') !== undefined)
const posts = () =>
  calls
    .filter((c) => c.method === 'POST' && c.path.includes('/requests/'))
    .map((c) => [c.path, JSON.parse(c.body!)])
const result = () => part(inTool(), 'handed-result').text()

describe('a question a lead hands to the user', () => {
  it('is a card in the place of the tool and above the field', async () => {
    await openLead({ worker: workerOf([askOf()]) })
    expect(inTool().element.contains(above().element)).toBe(false)
    for (const card of cards()) {
      expect(part(card, 'handed-from').text()).toBe('Fix tests asks')
      expect(part(card, 'handed-note').text()).toBe('This deletes data. Is that OK?')
      expect(part(card, 'request-title').text()).toBe('git push')
      expect(part(card, 'request-option').text()).toBe('Allow once')
    }
    expect(wrapper.text()).not.toContain('as the lead words it')
  })

  it('shows what the lead and the worker wrote as text', async () => {
    const request = { ...push, title: '<b>push</b>' }
    await openLead({ worker: workerOf([askOf({ note: '<i>x</i> **y**', request })]) })
    expect(part(above(), 'handed-note').text()).toBe('<i>x</i> **y**')
    expect(part(above(), 'request-title').text()).toBe('<b>push</b>')
    expect(above().findAll('b, i, strong')).toHaveLength(0)
  })

  it('comes when the lead hands it over', async () => {
    const waiting = askOf({ to: 'lead', by: null, note: null })
    await openLead({ worker: workerOf([waiting]), tool: { ok: null } })
    expect(part(inTool(), 'tool').exists()).toBe(true)
    expect(find('request').exists()).toBe(false)
    await asksAre([askOf()])
    for (const card of cards()) expect(part(card, 'request').exists()).toBe(true)
  })

  it('is found by the name of the worker, open and over', async () => {
    await openLead({ worker: workerOf([askOf()]) })
    const marked = () => segmentElements(inTool().element).map((el) => el.textContent)
    expect(marked()).toEqual(segmentsOf(askUser, null))
    await asksAre([askOf({ outcome: { label: 'Deny', by: 'user' } })])
    expect(marked()).toEqual(['Fix tests'])
  })

  it('stays a tool when it could not be handed over', async () => {
    await openLead({ worker: workerOf([]), tool: { ok: false, output: 'No such request.' } })
    expect(part(inTool(), 'tool-status').text()).toBe('Failed')
    expect(part(inTool(), 'tool-body').text()).toContain('No such request.')
  })

  it('of another team is not shown above the field', async () => {
    const other = { session: 'S9', hub: 'H1', title: 'Other', machine: 'OFFICE-PC' }
    await openLead({ worker: workerOf([askOf()], { lead: other }) })
    expect(above().exists()).toBe(false)
    expect(result()).toBe('No longer needed')
  })
})

describe('an answer from the conversation of the lead', () => {
  it('goes to the worker', async () => {
    answer(`POST ${LOCAL}`, { status: 204 })
    await openLead({ worker: workerOf([askOf()]) })
    await part(inTool(), 'request-option').trigger('click')
    await settle()
    expect(posts()).toEqual([[LOCAL, { optionId: 'allow' }]])
  })

  it('goes to the machine of the worker, picked, typed or answered', async () => {
    answer(`POST ${REMOTE}`, { status: 204 })
    await openLead({ remote: workerOf([askOf({ request: colour })], { owner: LAUNCH }) })
    await part(above(), 'question-option').setValue(true)
    await above().get('form').trigger('submit')
    await settle()
    await part(inTool(), 'reply-text').setValue('Neither')
    await part(inTool(), 'send-reply').trigger('click')
    await settle()
    expect(posts()).toEqual([
      [REMOTE, { answers: { '0': ['1'] } }],
      [REMOTE, { reply: 'Neither' }],
    ])
  })

  it('turns both cards off while it is sent', async () => {
    const { reply, give } = later()
    answer(`POST ${LOCAL}`, reply)
    await openLead({ worker: workerOf([askOf()]) })
    await part(above(), 'request-option').trigger('click')
    for (const card of cards()) expect(isOff(card)).toBe(true)
    give({ status: 204 })
    await settle()
  })

  it('that fails says why on the card, which can be used again', async () => {
    answer(`POST ${LOCAL}`, error(424, 'AGENT_REJECTED', 'busy'))
    await openLead({ worker: workerOf([askOf()]) })
    await part(above(), 'request-option').trigger('click')
    await settle()
    expect(part(above(), 'request-error').text()).toBe('busy')
    expect(isOff(above())).toBe(false)
  })

  it('that comes too late is no error', async () => {
    answer(`POST ${LOCAL}`, error(409, 'ALREADY_ANSWERED', 'Already answered.'))
    await openLead({ worker: workerOf([askOf()]) })
    await part(above(), 'request-option').trigger('click')
    await settle()
    expect(find('request-error').exists()).toBe(false)
    await asksAre([askOf({ outcome: { label: 'Deny', by: 'user' } })])
    expect(result()).toBe('Deny')
  })
})

describe('a question that is over', () => {
  const isOver = () => {
    expect(above().exists()).toBe(false)
    expect(options()).toHaveLength(0)
    return result()
  }

  it.each([
    ['answered in the worker', 'Allow once', { label: 'Allow once', by: 'user' as const }],
    ['cancelled', 'Cancelled', { label: null, by: null }],
  ])('as it was %s says so', async (_, words, outcome) => {
    await openLead({ worker: workerOf([askOf()]) })
    await asksAre([askOf({ outcome })])
    expect(isOver()).toBe(words)
    expect(part(inTool(), 'handed-title').text()).toBe('git push')
  })

  const size = { id: '1', text: 'What size?', multi: false, options: [{ id: '0', label: 'S' }] }
  const two: Request = { ...colour, questions: [...colour.questions!, size] }
  const numbered = '1. Which colour?\n2. What size?'
  it.each([
    ['answered', two, '1. Blue\n2. S', numbered, '1. Blue\n2. S'],
    ['cancelled', two, null, numbered, 'Cancelled'],
    ['allowed', push, 'Allow once', 'git push', 'Allow once'],
  ])('an answered question shows what was asked: %s', async (_, request, label, title, words) => {
    await openLead({ worker: workerOf([askOf({ request })]) })
    await asksAre([askOf({ request, outcome: { label, by: label === null ? null : 'user' } })])
    isOver()
    const parts = ['handed-title', 'handed-result'].map((name) => part(inTool(), name))
    expect(parts.map((p) => p.element.textContent)).toEqual([title, words])
    for (const p of parts) expect(p.classes()).toContain('whitespace-pre-wrap')
    expect(parts[0]!.element.parentElement!.classList).toContain('flex-col')
  })

  it('as the worker ended is no longer needed', async () => {
    await openLead({ worker: workerOf([askOf()]) })
    const ended = workerOf([], { state: 'ended' })
    await tell({ type: 'session.updated', session: 'W1', data: ended })
    expect(isOver()).toBe('No longer needed')
    await asksAre([])
    expect(isOver()).toBe('No longer needed')
  })

  it('as the worker was removed is no longer needed', async () => {
    await openLead({ worker: workerOf([askOf()]) })
    await tell({ type: 'session.removed', session: 'W1', data: {} })
    expect(isOver()).toBe('No longer needed')
    expect(part(inTool(), 'handed-from').text()).toBe('W1 asks')
  })
})

describe('a worker that cannot be answered from here', () => {
  it.each<[string, Page, string]>([
    [
      'its machine is offline',
      { remote: workerOf([askOf()], { owner: LAUNCH }), offline: true },
      "dev-box is offline. You can answer once it's connected again.",
    ],
    [
      'its machine has another version',
      { remote: workerOf([askOf()], { owner: LAUNCH }), box: { compatible: false } },
      "The Alweice Hub version on dev-box doesn't match this one.",
    ],
    [
      'another Hub started it',
      { worker: workerOf([askOf()], { owner: 'b'.repeat(64) }) },
      'This worker was started by another Hub. Answer it there.',
    ],
  ])('as %s says why', async (_, page, why) => {
    await openLead(page)
    for (const card of cards()) {
      expect(part(card, 'handed-why-not').text()).toBe(why)
      expect(isOff(card)).toBe(true)
      expect(part(card, 'reply-text').exists()).toBe(false)
    }
  })

  it('does not say it is over when the list kept of its machine lacks the question', async () => {
    await openLead({ remote: workerOf([], { owner: LAUNCH }), offline: true })
    expect(part(inTool(), 'handed-why-not').text()).toContain('dev-box is offline.')
    expect(part(inTool(), 'handed-result').exists()).toBe(false)
  })
})

describe('the page around the card', () => {
  const over = () => asksAre([askOf({ outcome: { label: 'Deny', by: 'user' } })])
  const input = () => find('chat-input').element

  async function scrolledTo(top: number) {
    const scroller = find('scroller')
    const el = scroller.element as HTMLElement
    const scrollTo = vi.fn()
    el.scrollTo = scrollTo as never
    Object.defineProperty(el, 'scrollHeight', { value: 1000, configurable: true })
    Object.defineProperty(el, 'clientHeight', { value: 500, configurable: true })
    el.scrollTop = top
    await scroller.trigger('scroll')
    return scrollTo
  }

  it('stays at the bottom as it comes and goes', async () => {
    await openLead({ worker: workerOf([]) })
    const scrollTo = await scrolledTo(500)
    await asksAre([askOf()])
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: 'auto' })
    scrollTo.mockClear()
    await over()
    expect(scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: 'auto' })
  })

  it('does not move for a reader who scrolled up', async () => {
    await openLead({ worker: workerOf([]) })
    const scrollTo = await scrolledTo(10)
    await asksAre([askOf()])
    await over()
    expect(scrollTo).not.toHaveBeenCalled()
    expect(find('scroller').element.scrollTop).toBe(10)
  })

  it.each([
    ['above the field', above],
    ['in the place of the tool', inTool],
  ])('gives the focus of the card %s to the field', async (_, card) => {
    await openLead({ worker: workerOf([askOf()]) })
    ;(part(card(), 'reply-text').element as HTMLElement).focus()
    await over()
    expect(document.activeElement).toBe(input())
  })

  it('leaves the focus where the user put it', async () => {
    await openLead({ worker: workerOf([askOf()]) })
    ;(part(above(), 'reply-text').element as HTMLElement).focus()
    const more = find('more').element as HTMLElement
    more.focus()
    await over()
    expect(document.activeElement).toBe(more)
  })

  it('leaves the field alone when the card never had the focus, or on a touch device', async () => {
    await openLead({ worker: workerOf([askOf()]) })
    ;(document.activeElement as HTMLElement).blur()
    await over()
    expect(document.activeElement).not.toBe(input())

    setTouchPrimary(true)
    await asksAre([askOf()])
    ;(part(above(), 'reply-text').element as HTMLElement).focus()
    await over()
    expect(document.activeElement).not.toBe(input())
  })
})

describe('a worker whose request waits for its lead', () => {
  it('shows it, says so, and lets the user answer', async () => {
    const worker = workerOf([askOf({ to: 'lead', by: null, note: null })])
    answer(`POST ${LOCAL}`, { status: 204 })
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', listOf([lead, worker]))
    answer('GET /api/sessions/W1/items', viewOf(worker, { pending: [push] }))
    await open('/sessions/W1')
    lastSocket().serverOpen()
    await tell({ type: 'hello', data: { run: 'R' } })
    expect(find('request-waits').text()).toBe('Waiting for lead')
    await options()[0]!.trigger('click')
    await settle()
    expect(posts()).toEqual([[LOCAL, { optionId: 'allow' }]])

    await asksAre([askOf()])
    expect(find('request-title').text()).toBe('git push')
    expect(find('request-waits').exists()).toBe(false)
  })
})
