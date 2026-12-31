import { flushPromises } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { resetSession, session } from '../src/session'
import { isOwn, resetSessions, sessionsOf, sessionsState, startSessions } from '../src/sessions'
import { openNewConversation, ui } from '../src/ui'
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
  RESUME,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
  type Reply,
} from './harness'

useFakeCore()

const MINE = LAUNCH
const THEIRS = 'b'.repeat(64)

const ok = (body: unknown) => ({ status: 200, body })
const LAUNCHES = 'GET /api/launches'
const launches = (...owners: string[]) => ok({ owners })
const reads = () => calls.filter((c) => c.path === '/api/launches').length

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

const running = (id: string, owner: string) => sessionOf(id, { state: 'running', owner })

const launchesChanged = (seq: number, machine = 'local') => ({
  machine,
  seq,
  type: 'launches.changed',
  session: null,
  data: {},
})

function hello() {
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: { m1: 'R1' } },
  })
}

describe('whose a conversation is', () => {
  async function signedIn(owned: Reply, ...owners: string[]) {
    session.phase = 'ready'
    session.signedIn = true
    answer(LAUNCHES, owned)
    answer('GET /api/machines', ok({ machines: [BOX], configHosts: [] }))
    const sessions = owners.map((owner, i) => running(`R${i}`, owner))
    answer('GET /api/machines/m1/api/sessions', ok({ sessions, seq: 0, run: 'R1' }))
    answer('GET /api/machines/m1/api/agents', ok({ agents: [] }))
    await startSessions()
    hello()
    await flushPromises()
  }
  const remote = () =>
    [...sessionsOf('m1').sessions!].reverse().map((s) => isOwn(s, 'm1'))

  it('on this machine, by what its owner says (V1)', () => {
    expect(isOwn(running('S1', 'self'), 'local')).toBe(true)
    expect(isOwn(running('S1', THEIRS), 'local')).toBe(false)
  })

  it('on another machine, by the owners the core lists (V2)', async () => {
    await signedIn(launches(MINE), MINE, THEIRS, 'self')
    expect(remote()).toEqual([true, false, false])
  })

  it('is not known on another machine until the owners are read', async () => {
    await signedIn('pending', MINE)
    expect(remote()).toEqual([null])
  })

  it("follows this Hub's launches.changed only (V3)", async () => {
    await signedIn(launches(), MINE)
    expect(remote()).toEqual([false])
    const before = reads()

    answer(LAUNCHES, launches(MINE))
    lastSocket().serverSend(launchesChanged(1, 'm1'))
    await flushPromises()
    expect(reads()).toBe(before)

    lastSocket().serverSend(launchesChanged(1))
    await flushPromises()
    expect(reads()).toBe(before + 1)
    expect(remote()).toEqual([true])
  })

  it('is read again after a resync, and forgotten on signing out (V4)', async () => {
    await signedIn(launches(), MINE)
    answer(LAUNCHES, launches(MINE))
    lastSocket().serverSend({ machine: 'local', seq: 9, type: 'resync', session: null, data: {} })
    await flushPromises()
    expect(remote()).toEqual([true])

    resetSessions()
    await signedIn('pending', MINE)
    expect(remote()).toEqual([null])
  })

  it('leaves the lists alone when it cannot be read, and is read on the next event (V13)', async () => {
    await signedIn(error(500, 'INTERNAL', 'no'), MINE)
    expect(session.phase).toBe('ready')
    expect(remote()).toEqual([null])

    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'session.added',
      session: 'S1',
      data: running('S1', 'self'),
    })
    expect(sessionsState.sessions?.map((s) => s.id)).toEqual(['S1'])

    answer(LAUNCHES, launches(MINE))
    lastSocket().serverSend(launchesChanged(2))
    await flushPromises()
    expect(remote()).toEqual([true])

    answer(LAUNCHES, error(500, 'INTERNAL', 'no'))
    lastSocket().serverSend(launchesChanged(3))
    await flushPromises()
    expect(remote()).toEqual([true])
  })
})

const byTest = (name: string) => wrapper.find(`[data-test=${name}]`)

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

const viewOf = (s: Session, over: Record<string, unknown> = {}) => ({
  items: [{ type: 'user', text: 'what was said' }],
  unavailable: false,
  session: s,
  pending: [],
  queued: [],
  turnRunning: false,
  seq: 0,
  model: 'one',
  mode: null,
  models: [
    { id: 'one', name: 'One' },
    { id: 'two', name: 'Two' },
  ],
  modes: [],
  ...over,
})

const at = (m: string, path: string) => (m === 'local' ? path : `/api/machines/${m}${path}`)
const posts = (path: string) => calls.filter((c) => c.method === 'POST' && c.path === path).length

let seq = 0

const listed = (m: string, s: Session) =>
  answer(
    `GET ${at(m, '/api/sessions')}`,
    ok({ sessions: [s], seq: ++seq, run: m === 'local' ? 'R' : 'R1' }),
  )

async function openOn(m: string, s: Session, over: Record<string, unknown> = {}) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', ok({ machines: [BOX], configHosts: [] }))
  answer('GET /api/machines/m1/api/sessions', ok({ sessions: [], seq: 0, run: 'R1' }))
  for (const x of ['local', 'm1']) {
    answer(`GET ${at(x, '/api/agents')}`, ok({ agents: [AGENT] }))
    answer(`GET ${at(x, '/api/commands')}`, ok({ commands: [COMPACT, RESUME, PLUGINS] }))
  }
  listed(m, s)
  answer(`GET ${at(m, `/api/sessions/${s.id}/items`)}`, ok(viewOf(s, over)))
  await open(m === 'local' ? `/sessions/${s.id}` : `/m/${m}/sessions/${s.id}`)
  hello()
  await settle()
}

async function send(type: string, data: unknown, machine = 'local', id = 'S1') {
  lastSocket().serverSend({ machine, seq: ++seq, type: `session.${type}`, session: id, data })
  await settle()
}

describe("another Hub's running conversation", () => {
  it('is only read, and can be ended (V5)', async () => {
    answer('POST /api/sessions/S1/end', { status: 202, body: {} })
    await openOn('local', running('S1', THEIRS), { turnRunning: true })
    expect(byTest('items').text()).toContain('what was said')
    expect(byTest('working').exists()).toBe(true)
    expect(byTest('chat-input').exists()).toBe(false)
    expect(byTest('stop').exists()).toBe(false)
    expect(byTest('ended').exists()).toBe(false)
    expect(byTest('started-elsewhere').text()).toContain('This conversation was started by another Hub.')
    expect(byTest('take-over').text()).toBe('Take over')

    await byTest('more').trigger('click')
    await byTest('end-session').trigger('click')
    await settle()
    expect(posts('/api/sessions/S1/end')).toBe(1)
  })

  it('shows neither the field nor the bar until it is known whose it is', async () => {
    const owned = later()
    answer(LAUNCHES, owned.reply)
    await openOn('m1', running('S1', MINE))
    const shown = () => ['chat-input', 'started-elsewhere', 'ended'].filter((x) => byTest(x).exists())
    expect(shown()).toEqual([])
    expect(byTest('items').text()).toContain('what was said')
    owned.give(launches(MINE))
    await settle()
    expect(shown()).toEqual(['chat-input'])
  })

  it('shows what the agent asks, with nothing to press (V7)', async () => {
    const options = [{ id: 'y', label: 'Yes' }]
    await openOn('local', sessionOf('S1', { state: 'waiting', owner: THEIRS }), {
      pending: [
        { requestId: 'r1', kind: 'permission', title: 'Run ls', body: null, options },
        {
          requestId: 'r2',
          kind: 'question',
          title: 'Some questions',
          body: null,
          options: [],
          questions: [{ id: 'q1', text: 'Which one?', multi: false, options }],
        },
      ],
    })
    expect(wrapper.findAll('[data-test=request]').map((r) => r.text())).toEqual([
      expect.stringContaining('Run ls'),
      expect.stringContaining('Which one?'),
    ])
    expect(byTest('request-option').attributes('disabled')).toBeDefined()
    expect(byTest('question-option').attributes('disabled')).toBeDefined()
    expect(byTest('submit-answer').exists()).toBe(false)
  })

  it('shows what is queued and what runs in the background, with nothing to press (V8)', async () => {
    const background = [
      { id: 'b1', kind: 'shell' as const, description: 'the build', startedAt: null, stoppable: true },
    ]
    const s = (owner: string) => sessionOf('S1', { state: 'running', owner, background })
    await openOn('local', s('self'), {
      turnRunning: true,
      canSendNow: true,
      queued: [
        { queueId: 'p1', text: 'and this' },
        { queueId: 'c1', text: '/compact', command: { name: 'compact' } },
      ],
    })
    await byTest('background-dock-toggle').trigger('click')
    const buttons = () =>
      ['send-now', 'cancel-queued', 'background-stop'].filter((x) => byTest(x).exists())
    expect(buttons()).toEqual(['send-now', 'cancel-queued', 'background-stop'])

    await send('updated', s(THEIRS))
    expect(buttons()).toEqual([])
    expect(byTest('items').text()).toContain('and this')
    expect(byTest('items').text()).toContain('Compact')
    expect(byTest('background-list').text()).toContain('the build')
  })
})

describe('Take over', () => {
  for (const [m, owner] of [
    ['local', 'self'],
    ['m1', MINE],
  ] as const) {
    it(`makes it this Hub's, on ${m} (V9)`, async () => {
      await openOn(m, running('S1', THEIRS))
      const taken = later()
      answer(`POST ${at(m, '/api/sessions/S1/take-over')}`, taken.reply)
      await byTest('take-over').trigger('click')
      await send('updated', running('S1', owner), m)
      if (m !== 'local') expect(byTest('started-elsewhere').exists()).toBe(true)
      answer(LAUNCHES, launches(...(m === 'local' ? [] : [MINE])))
      taken.give(ok(running('S1', owner)))
      await settle()
      expect(calls.filter((c) => c.path.endsWith('/take-over'))).toMatchObject([
        { method: 'POST', path: at(m, '/api/sessions/S1/take-over'), body: '{}' },
      ])
      expect(byTest('started-elsewhere').exists()).toBe(false)
      expect(document.activeElement).toBe(byTest('chat-input').element)
    })
  }

  it('is sent once while it goes on, says why it failed, and can be tried again (V10)', async () => {
    await openOn('local', running('S1', THEIRS))
    const taken = later()
    answer('POST /api/sessions/S1/take-over', taken.reply)
    const press = async () => {
      ;(byTest('take-over').element as HTMLElement).dispatchEvent(new MouseEvent('click'))
      await settle()
    }
    void press()
    await press()
    expect(byTest('take-over').attributes('disabled')).toBeDefined()
    await press()
    expect(posts('/api/sessions/S1/take-over')).toBe(1)

    taken.give(error(424, 'AGENT_ERROR', 'It did not answer.'))
    await settle()
    expect(byTest('take-over-error').text()).toBe("Couldn't take over: It did not answer.")

    answer('POST /api/sessions/S1/take-over', ok(running('S1', 'self')))
    await press()
    expect(posts('/api/sessions/S1/take-over')).toBe(2)
    expect(byTest('chat-input').exists()).toBe(true)
  })

  it('does not undo what happened before the answer came', async () => {
    await openOn('m1', running('S1', THEIRS), { turnRunning: true })
    const taken = later()
    answer('POST /api/machines/m1/api/sessions/S1/take-over', taken.reply)
    answer(LAUNCHES, launches(MINE))
    await byTest('take-over').trigger('click')
    const working = sessionOf('S1', { state: 'running', owner: MINE, turnRunning: true })
    await send('updated', working, 'm1')
    await send('state', { state: 'waiting', turnRunning: true }, 'm1')
    taken.give(ok(working))
    await settle()
    expect(sessionsOf('m1').sessions![0]!.state).toBe('waiting')
    expect(byTest('chat-input').exists()).toBe(true)
  })

  it('does not undo what happened while the owners were read', async () => {
    await openOn('m1', running('S1', THEIRS))
    answer('POST /api/machines/m1/api/sessions/S1/take-over', ok(running('S1', MINE)))
    const owned = later()
    answer(LAUNCHES, owned.reply)
    await byTest('take-over').trigger('click')
    await settle()
    await send('updated', sessionOf('S1', { state: 'ended' }), 'm1')
    owned.give(launches(MINE))
    await settle()
    expect(sessionsOf('m1').sessions![0]!.state).toBe('ended')
    expect(byTest('ended').exists()).toBe(true)
  })

  it('takes the focus a closed dialog leaves (ui.inputFocus)', async () => {
    await openOn('local', running('S1', THEIRS))
    ui.inputFocus = 'local/S1'
    await settle()
    expect(document.activeElement).toBe(byTest('take-over').element)
    expect(ui.inputFocus).toBeNull()
  })
})

describe('Take over in a team', () => {
  const TEAM_TAKE_OVER = 'POST /api/teams/take-over'
  const HUB = ok({ api: 2, version: '0.9.0', pid: 1, features: ['session-teams'], hubId: 'H1' })
  const lead = { session: 'L9', hub: 'H9', title: 'Ship v1', machine: 'laptop' }
  const worker = (owner: string) => ({ ...running('S1', owner), lead })
  const asked = () =>
    calls.filter((c) => c.path.endsWith('/take-over')).map((c) => [c.path, JSON.parse(c.body!)])
  const press = async () => {
    await byTest('take-over').trigger('click')
    await settle()
  }

  for (const [m, owner] of [
    ['local', 'self'],
    ['m1', MINE],
  ] as const) {
    it(`takes the whole team, on ${m} (V13)`, async () => {
      answer('GET /api/hub', HUB)
      answer(TEAM_TAKE_OVER, ok({ failed: [] }))
      await openOn(m, worker(THEIRS))
      answer(LAUNCHES, launches(MINE))
      listed(m, worker(owner))
      await press()
      expect(asked()).toEqual([['/api/teams/take-over', { session: { machine: m, id: 'S1' } }]])
      expect(byTest('started-elsewhere').exists()).toBe(false)
      expect(document.activeElement).toBe(byTest('chat-input').element)
    })
  }

  it('takes one that is in no team by itself (V13)', async () => {
    answer('GET /api/hub', HUB)
    answer('POST /api/sessions/S1/take-over', ok(running('S1', 'self')))
    await openOn('local', running('S1', THEIRS))
    await press()
    expect(asked()).toEqual([['/api/sessions/S1/take-over', {}]])
  })

  it('lists who cannot be reached, and can be tried again (V14)', async () => {
    const away = (id: string, title: string, on: string | null, machine: string) => ({
      session: { machine: on, id },
      title,
      machine,
    })
    const message = "Can't take over."
    const unreachable = [
      away('W1', 'Fix tests', 'm1', 'dev-box'),
      away('W2', '', null, 'laptop'),
    ]
    const body = { error: { code: 'TEAM_UNREACHABLE', message }, unreachable }
    answer('GET /api/hub', HUB)
    answer(TEAM_TAKE_OVER, { status: 409, body }, ok({ failed: [] }))
    await openOn('local', worker(THEIRS))
    await press()
    expect(byTest('take-over-error').text().split('\n')).toEqual([
      "Can't take over the team. This Hub can't reach:",
      'Fix tests · dev-box',
      'New conversation · laptop',
      'Connect that machine, or move the conversation out of the team on its own Hub.',
    ])
    expect(byTest('take-over').attributes('disabled')).toBeUndefined()
    listed('local', worker('self'))
    await press()
    expect(asked()).toHaveLength(2)
    expect(byTest('chat-input').exists()).toBe(true)
  })

  it('says why this one was not taken', async () => {
    const failed = [{ session: { machine: 'local', id: 'S1' }, title: 'S1', message: 'No answer.' }]
    answer('GET /api/hub', HUB)
    answer(TEAM_TAKE_OVER, ok({ failed }))
    await openOn('local', worker(THEIRS))
    await press()
    expect(byTest('take-over-error').text()).toBe("Couldn't take over: No answer.")
    expect(byTest('take-over').exists()).toBe(true)
  })

  it('names the others that were not taken, and goes on with them', async () => {
    const failed = [
      { session: { machine: 'm1', id: 'W2' }, title: 'Fix tests', message: 'No answer.' },
    ]
    answer('GET /api/hub', HUB)
    answer(TEAM_TAKE_OVER, ok({ failed }), ok({ failed: [] }))
    await openOn('local', worker(THEIRS))
    listed('local', worker('self'))
    await press()
    expect(byTest('chat-input').exists()).toBe(true)
    expect(byTest('team-problem').text()).toBe('Couldn\'t take over "Fix tests": No answer.')
    await byTest('team-again').trigger('click')
    await settle()
    expect(asked()).toHaveLength(2)
    expect(byTest('team-task').exists()).toBe(false)
  })

  it('is there for one still with another Hub while this Hub runs the team (V16)', async () => {
    answer('GET /api/hub', HUB)
    answer(TEAM_TAKE_OVER, ok({ failed: [] }))
    const left = { ...running('S1', THEIRS), lead: { ...lead, session: 'L1', hub: 'H1' } }
    const team = { hub: 'H1', held: false, elsewhere: [] }
    await openOn('m1', left)
    await send('added', { ...running('L1', 'self'), team }, 'local', 'L1')
    expect(byTest('take-over').exists()).toBe(true)
    answer(LAUNCHES, launches(MINE))
    listed('m1', { ...left, owner: MINE })
    await press()
    expect(asked()).toEqual([['/api/teams/take-over', { session: { machine: 'm1', id: 'S1' } }]])
    expect(byTest('chat-input').exists()).toBe(true)
  })
})

describe('a conversation taken over by another Hub', () => {
  const input = () => byTest('chat-input').element as HTMLTextAreaElement

  it('keeps what was typed, also over loading the page again (V11)', async () => {
    await openOn('local', running('S1', 'self'))
    input().focus()
    await byTest('chat-input').setValue('half a thou')
    const field = input()
    await send('updated', running('S1', THEIRS))
    expect(byTest('chat-input').exists()).toBe(false)
    expect(document.activeElement).not.toBe(field)
    await send('updated', running('S1', 'self'))
    expect(input().value).toBe('half a thou')

    await send('updated', running('S1', THEIRS))
    window.dispatchEvent(new Event('pagehide'))
    wrapper.unmount()
    resetSession()
    resetSessions()
    await openOn('local', running('S1', THEIRS))
    expect(byTest('chat-input').exists()).toBe(false)
    answer('POST /api/sessions/S1/take-over', ok(running('S1', 'self')))
    await byTest('take-over').trigger('click')
    await settle()
    expect(input().value).toBe('half a thou')
  })

  const refused = error(409, 'STARTED_ELSEWHERE', 'This session was started by another Hub.')
  const question = {
    requestId: 'r1',
    kind: 'permission',
    title: 'Run ls',
    body: null,
    options: [{ id: 'y', label: 'Yes' }],
  }
  const type = async () => {
    await byTest('chat-input').setValue('hello')
    await byTest('chat-input').trigger('keydown', { key: 'Enter' })
  }
  const pickModel = async () => {
    await wrapper.get('[id$=session-model]').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    const options = wrapper.findAll('[id$=session-model-list] [role=option]')
    await options.find((o) => o.text() === 'Two')!.trigger('mousedown')
  }
  const actions: [string, string, Record<string, unknown>, () => Promise<void>][] = [
    ['sending', 'POST prompts', {}, type],
    ['answering', 'POST requests/r1', { pending: [question] }, () => byTest('request-option').trigger('click')],
    ['stopping', 'POST interrupt', { turnRunning: true }, () => byTest('stop').trigger('click')],
    ['switching the model', 'PUT model', {}, pickModel],
  ]
  for (const m of ['local', 'm1']) {
    const mine = m === 'local' ? 'self' : MINE
    for (const [what, call, over, act] of actions) {
      it(`shows so once ${what} is refused, on ${m} (V12)`, async () => {
        const [method, path] = call.split(' ')
        answer(LAUNCHES, launches(MINE))
        await openOn(m, running('S1', mine), over)
        answer(`${method} ${at(m, `/api/sessions/S1/${path}`)}`, refused)
        listed(m, running('S1', THEIRS))
        const before = reads()
        await act()
        await settle()
        expect(reads()).toBeGreaterThan(before)
        expect(byTest('started-elsewhere').exists()).toBe(true)
        expect(byTest('chat-input').exists()).toBe(false)

        await send('updated', running('S1', mine), m)
        expect(byTest('chat-input').exists()).toBe(true)
        expect(wrapper.get('[data-test=conversation]').text()).not.toContain('started by another Hub')
      })
    }

    it(`shows so once resuming is refused, on ${m} (V12)`, async () => {
      await openOn(m, sessionOf('S1'))
      answer(`POST ${at(m, '/api/sessions/S1/resume')}`, refused)
      listed(m, running('S1', THEIRS))
      const before = reads()
      await byTest('resume').trigger('click')
      await settle()
      expect(reads()).toBeGreaterThan(before)
      expect(byTest('started-elsewhere').exists()).toBe(true)
      expect(byTest('ended').exists()).toBe(false)
    })
  }
})

describe('a conversation this window starts on another machine', () => {
  it('stays the ended bar at work until it is known to be this Hub\'s', async () => {
    await openOn('m1', sessionOf('S1'))
    const resumed = later()
    answer('POST /api/machines/m1/api/sessions/S1/resume', resumed.reply)
    await byTest('resume').trigger('click')
    await send('updated', running('S1', MINE), 'm1')
    expect(byTest('resuming').exists()).toBe(true)
    expect(byTest('started-elsewhere').exists()).toBe(false)

    const owned = later()
    answer(LAUNCHES, owned.reply)
    resumed.give(ok(running('S1', MINE)))
    await settle()
    expect(byTest('resuming').exists()).toBe(true)
    owned.give(launches(MINE))
    await settle()
    expect(byTest('chat-input').exists()).toBe(true)
  })

  it('opens as this Hub\'s once created, and also when the owners cannot be read (V13)', async () => {
    await openOn('m1', sessionOf('S1'))
    const added = running('S2', MINE)
    answer('POST /api/machines/m1/api/sessions', { status: 201, body: added })
    answer('GET /api/machines/m1/api/sessions/S2/items', ok(viewOf(added)))
    const create = async () => {
      openNewConversation({ cwd: '/w', machine: 'm1' })
      await settle()
      await byTest('new-conversation-form').trigger('submit')
      await settle()
    }
    answer(LAUNCHES, launches(MINE))
    await create()
    expect(router.currentRoute.value.path).toBe('/m/m1/sessions/S2')
    expect(byTest('chat-input').exists()).toBe(true)

    const other = running('S3', 'c'.repeat(64))
    answer('POST /api/machines/m1/api/sessions', { status: 201, body: other })
    answer('GET /api/machines/m1/api/sessions/S3/items', ok(viewOf(other)))
    answer(LAUNCHES, error(500, 'INTERNAL', 'no'))
    await create()
    expect(router.currentRoute.value.path).toBe('/m/m1/sessions/S3')
    expect(session.phase).toBe('ready')
    expect(sessionsOf('m1').sessions!.map((s) => s.id)).toContain('S3')
  })
})
