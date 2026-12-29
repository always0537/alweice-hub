// `/reload` (PRD-74): when it restarts the conversation shown, and what is said when it does not.
// How a restart goes on from there is in `restart.test.ts`.
import { afterEach, describe, expect, it } from 'vitest'
import type { ItemsView, Session } from '../src/api'
import { resetCommands } from '../src/commands'
import { loadDraft, saveDraft } from '../src/draft'
import { resetRestarts, restartState } from '../src/restart'
import { sessionsOf } from '../src/sessions'
import { ui } from '../src/ui'
import { openSession, tabs } from '../src/workspace/tabs'
import {
  answer,
  calls,
  COMPACT,
  error,
  lastSocket,
  later,
  LAUNCH,
  open,
  PLUGINS,
  RELOAD,
  RESUME,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { machine, viewOf } from './project-plugins-helpers'

useFakeCore()
afterEach(() => {
  resetRestarts()
  ui.inputFocus = null
})

const END = 'POST /api/sessions/S1/end'
const AGAIN = 'POST /api/sessions/S1/resume'
const PROMPT = 'POST /api/sessions/S1/prompts'
const S1 = sessionOf('S1', { state: 'running', lastSentAt: 1 })
const S2 = sessionOf('S2', { state: 'running', lastSentAt: 1 })
const S3 = sessionOf('S3', { state: 'running', title: '' })
const ok = (body: unknown, status = 200) => ({ status, body })
const ended = ok({}, 202)
const LISTED = ok({ commands: [COMPACT, RESUME, PLUGINS, RELOAD] })

let seq = 0
async function now(over: Partial<Session>, s = S1, from = 'local') {
  const data = { ...s, ...over }
  lastSocket().serverSend({ machine: from, seq: ++seq, type: 'session.updated', session: s.id, data })
  await settle()
}

/** Signed in on `s`, whose conversation is `view`, with S2 beside it. */
async function shows(s: Session = S1, view: Partial<ItemsView> = {}) {
  seq = 0
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/commands', LISTED)
  answer('GET /api/sessions', ok({ sessions: [s, S2], seq: 0, run: 'R' }))
  answer('GET /api/sessions/S1/items', viewOf(s, view))
  answer('GET /api/sessions/S2/items', viewOf(S2))
  answer('GET /api/sessions/S3/items', viewOf(S3, { items: [] }))
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
  calls.length = 0
}

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const input = () => wrapper.get<HTMLTextAreaElement>('[data-test=chat-input]')
const typed = () => input().element.value
const said = () => (byTest('send-error').exists() ? byTest('send-error').text() : null)
/** Everything asked of the core that changes something in a session. */
const sent = () =>
  calls
    .filter((c) => c.method !== 'GET' && c.path.includes('/sessions'))
    .map((c) => `${c.method} ${c.path}`)

async function send(text: string) {
  await input().setValue(text)
  await settle()
  await input().trigger('keydown', { key: 'Enter' })
  await settle()
}

it('is offered under `/`, without arguments', async () => {
  await shows()
  await input().setValue('/rel')
  await settle()
  const [option, ...others] = wrapper.findAll('[data-test=slash-option]')
  expect(others).toEqual([])
  expect(option!.findAll('span').map((s) => s.element.textContent)).toEqual([
    '/reload',
    'Restart the agent so it uses changed settings',
  ])
})

describe('restarts the conversation', () => {
  it.each(['/reload', '/reload ', '/reload\n', '/reload \n\n '])('%j', async (text) => {
    await shows()
    answer(END, ended)
    answer(AGAIN, ok(S1))
    saveDraft('local/S1', text)
    await send(text)
    expect(sent()).toEqual([END])
    expect(typed()).toBe('')
    expect(loadDraft('local/S1')).toBeNull()
    await now({ state: 'ended' })
    expect(sent()).toEqual([END, AGAIN])
    expect(sessionsOf('local').sessions!.find((s) => s.id === 'S1')!.state).toBe('running')
    expect(said()).toBeNull()
    expect(document.activeElement).toBe(input().element)
  })

  it('sent before the command list was read', async () => {
    const list = later()
    await shows()
    resetCommands()
    answer('GET /api/commands', list.reply)
    answer(END, ended)
    await send('/reload')
    expect(sent()).toEqual([])
    list.give(LISTED)
    await settle()
    expect(sent()).toEqual([END])
    expect(typed()).toBe('')
  })

  it('once: sent again meanwhile, nothing happens', async () => {
    await shows()
    answer(END, 'pending')
    await send('/reload')
    await send('/reload')
    expect(sent()).toEqual([END])
    expect(typed()).toBe('/reload')
    expect(said()).toBeNull()
  })

  it('one nothing was said in: a new one takes its place', async () => {
    await shows({ ...S1, title: '', lastSentAt: null }, { items: [] })
    openSession('local', 'S2')
    await settle()
    openSession('local', 'S1')
    await settle()
    const ids = () => tabs.value.map((t) => (t.kind === 'session' ? t.id : t.path))
    expect(ids()).toEqual(['S1', 'S2'])
    answer('POST /api/sessions', ok(S3, 201))
    answer('DELETE /api/sessions/S1', { status: 204 })
    await send('/reload')
    expect(sent()).toEqual(['POST /api/sessions', 'DELETE /api/sessions/S1'])
    expect(ids()).toEqual(['S3', 'S2'])
    expect(typed()).toBe('')
    expect(said()).toBeNull()
  })

  it.each([
    ['', LISTED],
    [', also when its Hub is too old to list it', ok({ commands: [COMPACT, RESUME, PLUGINS] })],
  ])('of another machine, through it%s', async (_, commands) => {
    const api = '/api/machines/a/api'
    const own = { ...S1, owner: LAUNCH }
    seq = 0
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/launches', ok({ owners: [LAUNCH] }))
    answer('GET /api/machines', ok({ machines: [machine('a')], configHosts: [] }))
    answer(`GET ${api}/sessions`, ok({ sessions: [own], seq: 0, run: 'Ra' }))
    answer(`GET ${api}/agents`, ok({ agents: [] }))
    answer(`GET ${api}/quotas`, ok({ seq: 0, quotas: [] }))
    answer(`GET ${api}/commands`, commands)
    answer(`GET ${api}/sessions/S1/items`, viewOf(own))
    await open('/m/a/sessions/S1')
    lastSocket().serverOpen()
    lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
    lastSocket().serverSend({ machine: 'a', seq: 0, type: 'hello', session: null, data: { run: 'Ra' } })
    await settle()
    calls.length = 0
    answer(`POST ${api}/sessions/S1/end`, ended)
    answer(`POST ${api}/sessions/S1/resume`, ok(own))
    await send('/reload')
    await now({ state: 'ended' }, own, 'a')
    expect(sent()).toEqual([`POST ${api}/sessions/S1/end`, `POST ${api}/sessions/S1/resume`])
    expect(typed()).toBe('')
    expect(said()).toBeNull()
  })
})

describe('does not restart it, and says why', () => {
  const request = { requestId: 'r1', kind: 'permission', title: 'Run', body: null, options: [] }
  const task = { id: 't1', kind: 'command', title: 'x' }
  it.each<[string, string, object, object]>([
    ['question', "Answer the agent's question first.", {}, { pending: [request] }],
    ['working', 'Wait until the agent has finished.', { turnRunning: true }, { turnRunning: true }],
    ['queued', 'Messages are still waiting to be sent.', {}, { queued: [{ queueId: 'p1', text: 'x' }] }],
    ['background', 'Stop the background tasks first.', { background: [task] }, {}],
    ['unsaid', 'Send a message first.', { lastSentAt: null }, { items: [] }],
    ['loading', "This conversation can't be reloaded now.", {}, { unavailable: true }],
  ])('%s', async (_, why, over, view) => {
    await shows({ ...S1, ...over }, view as Partial<ItemsView>)
    await send('/reload')
    expect(said()).toBe(why)
    expect(typed()).toBe('/reload')
    expect(sent()).toEqual([])
  })

  it('text after it, before any other reason', async () => {
    await shows({ ...S1, turnRunning: true }, { turnRunning: true })
    await send('/reload now')
    expect(said()).toBe('Remove the text after /reload.')
    expect(typed()).toBe('/reload now')
    expect(sent()).toEqual([])
  })
})

it.each(['/reload-plugins', '/reloadx', ' /reload', '\n/reload'])(
  '%j is a message',
  async (text) => {
    await shows()
    answer(PROMPT, ok({ queueId: 'p1' }, 202))
    await send(text)
    expect(sent()).toEqual([PROMPT])
    expect(JSON.parse(calls.find((c) => c.method === 'POST')!.body!).text).toBe(text)
  },
)

describe('what fails', () => {
  it('ending it: it runs on, and the field says why', async () => {
    await shows()
    answer(END, error(502, 'AGENT_FAILED', 'boom'))
    await send('/reload')
    expect(said()).toBe("Couldn't restart: boom")
    expect(sent()).toEqual([END])
    expect(byTest('ended').exists()).toBe(false)
  })

  it('ending it, with another conversation shown by then: nothing there', async () => {
    await shows()
    const ending = later()
    answer(END, ending.reply)
    await send('/reload')
    openSession('local', 'S2')
    await settle()
    ending.give(error(502, 'AGENT_FAILED', 'boom'))
    await settle()
    expect(restartState('local', 'S1').error).toBe("Couldn't restart: boom")
    expect(byTest('chat-input').exists()).toBe(true)
    expect(said()).toBeNull()
  })

  it('resuming it: the ended bar says why, and it can be tried again', async () => {
    await shows()
    answer(END, ended)
    answer(AGAIN, error(424, 'AGENT_START_FAILED', 'boom'), ok(S1))
    await send('/reload')
    await now({ state: 'ended' })
    expect(byTest('ended').text()).toContain('boom')
    expect(said()).toBeNull()
    expect(sessionsOf('local').sessions!.map((s) => s.id)).toContain('S1')
    await byTest('resume').trigger('click')
    await settle()
    expect(sent()).toEqual([END, AGAIN, AGAIN])
    expect(byTest('chat-input').exists()).toBe(true)
    expect(said()).toBeNull()
  })
})
