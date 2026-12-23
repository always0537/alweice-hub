// Signing in to an agent's account from Agent settings (PRD-45): following the sign-ins of a
// machine's agents (signIns.ts), then the row's button and steps. The clock is fake throughout.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Agent, AgentSignIn } from '../src/api'
import { session } from '../src/session'
import { resetSessions } from '../src/sessions'
import {
  agentsAsked,
  agentsRead,
  removedAgents,
  signInOf,
  startSignIn,
  watchSignIns,
} from '../src/signIns'
import { answer, calls, error, later, open, state, useFakeCore } from './harness'

useFakeCore()

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
})

const URL1 = 'https://example.com/authorize?n=1'

const signIn = (over: Partial<AgentSignIn> = {}): AgentSignIn => ({
  agentId: 'A1',
  attempt: 'T1',
  state: 'starting',
  url: null,
  code: null,
  incomplete: false,
  reason: null,
  ...over,
})
const paste = (over: Partial<AgentSignIn> = {}) =>
  signIn({ state: 'paste_code', url: URL1, ...over })
const ok = (body: unknown) => ({ status: 200, body })
const kept = (...signIns: AgentSignIn[]) => ok({ run: 'R1', signIns })
const keptIn = (run: string, ...signIns: AgentSignIn[]) => ok({ run, signIns })

const agent = (id = 'A1', over: Partial<Agent> = {}): Agent => ({
  id,
  name: 'work',
  kind: 'k',
  kindName: 'Some CLI',
  isDefaultDir: true,
  dirPath: '/h/.k',
  status: 'not_signed_in',
  hint: 'Sign in from Agent settings.',
  ...over,
})

const LIST = 'GET /api/agents/sign-ins'
const START = 'POST /api/agents/A1/sign-in'
/** Machine `a`'s `METHOD /path`. */
const onA = (key: string) => key.replace(' /api/', ' /api/machines/a/api/')

const asked = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key)
const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms)
/** Lets what is under way settle, without moving the clock. */
const settled = async () => {
  for (let i = 0; i < 5; i++) await pass(0)
}

describe('following the sign-ins', () => {
  const stops: ((closed: boolean) => void)[] = []
  afterEach(() => {
    for (const stop of stops.splice(0)) stop(false)
  })

  /** Opens Agent settings of machine `m` as far as signIns.ts sees it. */
  async function watchOn(m = 'local') {
    const reload = vi.fn()
    const stop = watchSignIns(m, reload)
    stops.push(stop)
    await settled()
    return { reload, stop }
  }
  const agentsNow = (...agents: Agent[]) => agentsRead('local', agents, agentsAsked())
  const shown = (m = 'local', id = 'A1') => signInOf(m, id)

  it('it asks once a second only while one goes on', async () => {
    answer(LIST, kept())
    const first = await watchOn()
    expect(asked(LIST)).toHaveLength(1)
    await pass(5000)
    expect(asked(LIST)).toHaveLength(1)
    first.stop(true)

    const slow = later()
    answer(LIST, kept(paste()), slow.reply, kept(paste()), kept(signIn({ state: 'timed_out' })))
    calls.length = 0
    await watchOn()
    expect(asked(LIST)).toHaveLength(1)
    await pass(999)
    expect(asked(LIST)).toHaveLength(1)
    await pass(1)
    expect(asked(LIST)).toHaveLength(2)
    // The second is slow: no other one meanwhile, and the next a second after its answer.
    await pass(4000)
    expect(asked(LIST)).toHaveLength(2)
    slow.give(kept(paste()))
    await settled()
    await pass(999)
    expect(asked(LIST)).toHaveLength(2)
    await pass(1)
    expect(asked(LIST)).toHaveLength(3)
    // All over: no more.
    await pass(1000)
    expect(asked(LIST)).toHaveLength(4)
    await pass(5000)
    expect(asked(LIST)).toHaveLength(4)

    // Nor once Agent settings is closed.
    answer(LIST, kept(paste({ attempt: 'T2' })))
    const last = await watchOn()
    last.stop(true)
    calls.length = 0
    await pass(5000)
    expect(asked(LIST)).toHaveLength(0)
  })

  it('a sign-in started elsewhere is shown', async () => {
    answer(LIST, kept(paste()))
    await watchOn()
    expect(shown()).toEqual({
      state: 'paste_code',
      url: URL1,
      code: null,
      incomplete: false,
      reason: null,
    })
  })

  it('an answer asked for before the start is dropped', async () => {
    const old = later()
    answer(LIST, old.reply, kept(paste()))
    await watchOn()
    answer(START, ok(signIn()))
    await startSignIn('local', 'A1')
    old.give(kept())
    await settled()
    expect(shown()?.state).toBe('starting')
    await pass(1000)
    expect(shown()?.state).toBe('paste_code')
  })

  it('locking keeps the sign-in', async () => {
    answer(LIST, kept(paste()), error(423, 'LOCKED', 'Locked.'))
    const { stop } = await watchOn()
    await pass(1000)
    // Locking unmounts Agent settings and forgets the lists.
    stop(false)
    resetSessions()
    answer(LIST, 'pending')
    await watchOn()
    expect(shown()?.state).toBe('paste_code')
  })

  it('a restarted Hub is said so', async () => {
    answer(LIST, kept(paste()), keptIn('R2'))
    const { reload } = await watchOn()
    await pass(1000)
    expect(shown()).toMatchObject({ state: 'failed', reason: 'restarted' })
    expect(reload).toHaveBeenCalledTimes(1)
    agentsNow(agent())
    expect(shown()).toMatchObject({ state: 'failed', reason: 'restarted' })
    await pass(5000)
    expect(asked(LIST)).toHaveLength(2)
  })

  it('a restarted Hub is said so when no run is known', async () => {
    const old = later()
    answer(LIST, old.reply, kept())
    await watchOn()
    answer(START, ok(signIn()))
    await startSignIn('local', 'A1')
    old.give(kept())
    await pass(1000)
    expect(shown()).toMatchObject({ state: 'failed', reason: 'restarted' })
  })

  it('a result gone by itself is no failure', async () => {
    answer(LIST, kept(paste()), kept())
    const { reload } = await watchOn()
    await pass(1000)
    expect(shown()).toBeNull()
    expect(reload).toHaveBeenCalledTimes(1)
    agentsNow(agent())
    expect(shown()).toBeNull()
    expect(removedAgents('local')).toEqual([])
  })

  it('a lost machine is said so', async () => {
    const list = onA(LIST)
    const lost = { state: 'failed', reason: 'lost' }
    for (const code of ['MACHINE_OFFLINE', 'MACHINE_INCOMPATIBLE', 'MACHINE_NOT_FOUND']) {
      answer(list, kept(paste({ attempt: code })), error(502, code, 'No.'))
      const { stop } = await watchOn('a')
      expect(shown('a')?.state).toBe('paste_code')
      await pass(1000)
      expect(shown('a')).toMatchObject(lost)
      stop(true)
    }

    // Four in a row, then an answer: nothing happened. Then five.
    const no = error(502, 'MACHINE_UNREACHABLE', 'No.')
    answer(list, kept(paste()), no, no, no, no, kept(paste()), no, no, no, no, no)
    await watchOn('a')
    await pass(5000)
    expect(shown('a')?.state).toBe('paste_code')
    await pass(4000)
    expect(shown('a')?.state).toBe('paste_code')
    await pass(1000)
    expect(shown('a')).toMatchObject(lost)

    // Trying again ends the old one first, for a new link; when it cannot, it stays lost.
    const end = onA('DELETE /api/agents/A1/sign-in?attempt=T1')
    answer(end, no, { status: 204 })
    answer(onA(START), ok(signIn({ attempt: 'T2' })))
    await startSignIn('a', 'A1')
    expect(shown('a')).toMatchObject(lost)
    expect(asked(onA(START))).toHaveLength(0)
    answer(list, kept(paste({ attempt: 'T2' })))
    calls.length = 0
    await startSignIn('a', 'A1')
    expect(calls.map((c) => c.method)).toEqual(['DELETE', 'POST'])
    expect(shown('a')?.state).toBe('starting')
  })

  it('a lost sign-in that got through', async () => {
    const list = onA(LIST)
    const off = error(502, 'MACHINE_OFFLINE', 'No.')
    answer(list, kept(paste()), off, kept(paste()), kept(signIn({ state: 'succeeded' })))
    const { reload } = await watchOn('a')
    await pass(1000)
    expect(shown('a')).toMatchObject({ state: 'failed', reason: 'lost' })
    // Back, and still going on: its link is not offered again.
    await pass(1000)
    expect(shown('a')).toMatchObject({ state: 'failed', reason: 'lost' })
    await pass(1000)
    expect(shown('a')?.state).toBe('succeeded')
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('a lost sign-in that ended otherwise stays lost', async () => {
    const list = onA(LIST)
    const off = error(502, 'MACHINE_OFFLINE', 'No.')
    answer(list, kept(paste()), off, kept(signIn({ state: 'timed_out' })))
    await watchOn('a')
    await pass(10_000)
    expect(shown('a')).toMatchObject({ state: 'failed', reason: 'lost' })
    expect(asked(list)).toHaveLength(3)
  })

  it('a missed answer changes nothing', async () => {
    session.phase = 'ready'
    answer(LIST, kept(paste()), 'network-error', error(500, 'INTERNAL', 'No.'), kept(paste()))
    await watchOn()
    await pass(1000)
    expect(asked(LIST)).toHaveLength(2)
    expect(shown()?.state).toBe('paste_code')
    await pass(1000)
    expect(asked(LIST)).toHaveLength(3)
    expect(shown()?.state).toBe('paste_code')
    await pass(1000)
    expect(asked(LIST)).toHaveLength(4)
    expect(session.phase).toBe('ready')
  })

  it('the first answer missed is asked for again', async () => {
    session.phase = 'ready'
    answer(LIST, 'network-error', kept())
    await watchOn()
    await pass(5000)
    expect(asked(LIST)).toHaveLength(2)
  })

  it('a result seen is not shown again', async () => {
    const done = kept(signIn({ state: 'succeeded' }))
    answer(LIST, done)
    // Of another device, and not seen yet.
    const { stop } = await watchOn()
    agentsNow(agent())
    expect(shown()?.state).toBe('succeeded')
    stop(true)
    await watchOn()
    agentsNow(agent())
    expect(shown()).toBeNull()
  })

  it('a result is not lost with the lock', async () => {
    answer(LIST, kept(signIn({ state: 'succeeded' })))
    const { stop } = await watchOn()
    agentsNow(agent())
    stop(false)
    await watchOn()
    expect(shown()?.state).toBe('succeeded')
  })

  it('signing out forgets', async () => {
    answer('GET /api/auth/state', state(true, true))
    answer(LIST, kept(paste()))
    await open('/')
    const { stop } = await watchOn()
    expect(shown()?.state).toBe('paste_code')
    const start = later()
    answer('POST /api/agents/A2/sign-in', start.reply)
    const starting = startSignIn('local', 'A2')
    stop(false)
    session.signedIn = false
    await settled()
    expect(shown()).toBeNull()
    // Nor does an answer that comes late bring one back.
    start.give(ok(paste({ agentId: 'A2' })))
    await starting
    expect(shown('local', 'A2')).toBeNull()
  })

  it('only agents asked for later tell of a removed one', async () => {
    answer(LIST, kept(paste()))
    agentsNow(agent())
    const before = agentsAsked()
    await watchOn()
    agentsRead('local', [], before)
    expect(removedAgents('local')).toEqual([])
    expect(shown()?.state).toBe('paste_code')
    agentsNow()
    expect(removedAgents('local')).toEqual([{ agentId: 'A1', name: 'work' }])
    // Not asked about any more.
    calls.length = 0
    await pass(5000)
    expect(asked(LIST)).toHaveLength(0)
  })
})
