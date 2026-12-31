import { beforeEach, describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { sessionsState } from '../src/sessions'
import { ui } from '../src/ui'
import {
  answer,
  calls,
  COMPACT,
  lastSocket,
  LAUNCH,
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

const BOX: MachineView = {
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
  remoteApi: 2,
}
const AGENT = {
  id: 'A1',
  name: 'work',
  kind: 'claude',
  kindName: 'Claude Code',
  isDefaultDir: true,
  dirPath: '/h/.claude',
  status: 'ok',
  hint: null,
}
const THEIRS = 'b'.repeat(64)
const SAID = [
  { type: 'user', text: 'what was said' },
  { type: 'assistant', text: 'what was answered' },
]

let seq = 0

beforeEach(() => {
  seq = 0
  sessionsState.sessions = null
  sessionsState.hasAgents = null
})

const ok = (body: unknown) => ({ status: 200, body })
const at = (m: string, path: string) => (m === 'local' ? path : `/api/machines/${m}${path}`)
const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)
const itemsPath = (id: string, m = 'local') => at(m, `/api/sessions/${id}/items`)
const reads = (id: string) => calls.filter((c) => c.path === itemsPath(id)).length

const returning = (id = 'S1', over: Partial<Session> = {}) =>
  sessionOf(id, { state: 'running', returning: true, ...over })
const back = (id = 'S1', over: Partial<Session> = {}) => sessionOf(id, { state: 'running', ...over })

function answerItems(s: Session, over: Record<string, unknown> = {}, m = 'local') {
  const view = {
    items: SAID,
    unavailable: false,
    session: s,
    pending: [],
    queued: [],
    turnRunning: false,
    seq,
    model: null,
    mode: null,
    models: null,
    modes: null,
    ...over,
  }
  answer(`GET ${itemsPath(s.id, m)}`, ok(view))
}

const MODES = {
  mode: 'plan',
  modes: [
    { id: 'plan', name: 'Plan' },
    { id: 'default', name: 'Default' },
  ],
}

async function openOn(m: string, sessions: Session[], over: Record<string, unknown> = {}) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/launches', ok({ owners: [LAUNCH] }))
  answer('GET /api/machines', ok({ machines: [BOX], configHosts: [] }))
  for (const x of ['local', 'm1']) {
    answer(`GET ${at(x, '/api/agents')}`, ok({ agents: [AGENT] }))
    answer(`GET ${at(x, '/api/commands')}`, ok({ commands: [COMPACT] }))
    const list = { sessions: x === m ? sessions : [], seq: 0, run: x === 'local' ? 'R' : 'R1' }
    answer(`GET ${at(x, '/api/sessions')}`, ok(list))
  }
  for (const s of sessions) answerItems(s, over, m)
  const path = `/sessions/${sessions[0]!.id}`
  await open(m === 'local' ? path : `/m/${m}${path}`)
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: { m1: 'R1' } },
  })
  await settle()
}

async function send(type: string, data: unknown, id = 'S1', machine = 'local') {
  lastSocket().serverSend({ machine, seq: ++seq, type: `session.${type}`, session: id, data })
  await settle()
}

async function go(id: string) {
  await router.push(`/sessions/${id}`)
  await settle()
}

const below = () =>
  ['returning', 'chat-input', 'started-elsewhere', 'ended'].filter((x) => byTest(x).exists())

describe('a conversation the Hub is bringing back', () => {
  it('shows what was said, and that it is resuming', async () => {
    await openOn('local', [returning()])
    expect(byTest('items').text()).toContain('what was said')
    expect(byTest('items').text()).toContain('what was answered')
    expect(byTest('returning-text').text()).toBe('Resuming…')
    expect(below()).toEqual(['returning'])
    expect(byTest('resume').exists()).toBe(false)
    expect(byTest('working').exists()).toBe(false)
    expect(wrapper.text()).not.toContain('This conversation has ended.')
  })

  it('back: read again, with the field, its menus and what was typed before', async () => {
    await openOn('local', [back()])
    await byTest('chat-input').setValue('half a thou')
    await send('updated', returning())
    expect(below()).toEqual(['returning'])

    const before = reads('S1')
    answerItems(back(), { ...MODES, items: [...SAID, { type: 'assistant', text: 'more' }], seq: 9 })
    await send('updated', back())
    expect(reads('S1')).toBe(before + 1)
    expect(below()).toEqual(['chat-input'])
    expect(byTest('items').text()).toContain('more')
    expect(byTest('mode-menu').exists()).toBe(true)
    expect((byTest('chat-input').element as HTMLTextAreaElement).value).toBe('half a thou')
  })

  it('the field takes the focus only once it is there', async () => {
    await openOn('local', [returning()])
    ui.inputFocus = 'local/S1'
    await settle()
    expect(ui.inputFocus).toBe('local/S1')
    await send('updated', back())
    expect(document.activeElement).toBe(byTest('chat-input').element)
  })

  it('not back: ended, with the reason and Resume', async () => {
    await openOn('local', [returning()])
    await send('updated', sessionOf('S1', { exitReason: 'boom' }))
    expect(below()).toEqual(['ended'])
    expect(byTest('exited').text()).toBe('work exited: boom')
    expect(byTest('resume').attributes('disabled')).toBeUndefined()
  })

  it('one of several is back: that one can be used, the others are still resuming', async () => {
    await openOn('local', [returning('S1'), returning('S2'), returning('S3')])
    await send('updated', back('S2'), 'S2')
    expect(below()).toEqual(['returning'])
    await go('S2')
    expect(below()).toEqual(['chat-input'])
    await go('S3')
    expect(below()).toEqual(['returning'])
  })

  it.each([
    ['local', 'local'],
    ['another machine', 'm1'],
  ])("another Hub's, on %s: no Take over until it is back", async (_, m) => {
    await openOn(m, [returning('S1', { owner: THEIRS })])
    expect(below()).toEqual(['returning'])
    await send('updated', back('S1', { owner: THEIRS }), 'S1', m)
    expect(below()).toEqual(['started-elsewhere'])
  })

  it('an older Hub that does not say so: as any other', async () => {
    const { returning: _, ...older } = back('S1', { owner: LAUNCH })
    await openOn('m1', [older as Session])
    expect(below()).toEqual(['chat-input'])
  })

  it('can be ended', async () => {
    answer('POST /api/sessions/S1/end', { status: 202, body: {} })
    await openOn('local', [returning()])
    await byTest('more').trigger('click')
    await byTest('end-session').trigger('click')
    await settle()
    expect(calls.filter((c) => c.path === '/api/sessions/S1/end')).toHaveLength(1)
    await send('updated', sessionOf('S1'))
    expect(below()).toEqual(['ended'])
    expect(byTest('ended-text').text()).toBe('This conversation has ended.')
  })

  it('a message that waits is queued, and not sent when it does not come back', async () => {
    const compact = { queueId: 'c1', text: '/compact', command: { name: 'compact' } }
    await openOn('local', [returning()], { queued: [{ queueId: 'p1', text: 'and this' }, compact] })
    expect(byTest('items').text()).toContain('and this')
    expect(byTest('queued').text()).toBe('Queued')
    expect(byTest('send-now').exists()).toBe(false)
    expect(byTest('cancel-queued').exists()).toBe(false)

    await send('prompt_dropped', { queueId: 'p1' })
    await send('prompt_dropped', { queueId: 'c1' })
    await send('updated', sessionOf('S1', { exitReason: 'boom' }))
    await unfold()
    expect(byTest('queued').exists()).toBe(false)
    expect(byTest('not-sent').text()).toBe('Not sent')
    expect(byTest('items').text()).toContain('and this')
  })
})
