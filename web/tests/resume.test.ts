import { flushPromises } from '@vue/test-utils'
import { beforeEach, describe, expect, it } from 'vitest'
import type { Session } from '../src/api'
import { machinesState } from '../src/machines'
import { resumeFailure, resumeState, startResume } from '../src/resume'
import { session } from '../src/session'
import { replaceSession, resetSessions, sessionsState } from '../src/sessions'
import { teamTasks } from '../src/teamTasks'
import { texts } from '../src/texts'
import { answer, calls, error, later, sessionOf, useFakeCore } from './harness'

useFakeCore()

const RESUME = 'POST /api/sessions/S1/resume'
const ok = (body: unknown) => ({ status: 200, body })
const running = sessionOf('S1', { state: 'running' })
const refused = error(424, 'AGENT_START_FAILED', 'boom')
const posts = () => calls.filter((c) => c.path.endsWith('/resume'))
const stateNow = () => sessionsState.sessions!.find((s) => s.id === 'S1')?.state

beforeEach(() => {
  session.phase = 'ready'
  sessionsState.sessions = [sessionOf('S2'), sessionOf('S1')]
})

describe('startResume', () => {
  it('is resuming until the core answers, then the list has it running', async () => {
    const held = later()
    answer(RESUME, held.reply)
    const st = resumeState('local', 'S1')
    expect(st).toEqual({ resuming: false, error: '' })
    const done = startResume('local', 'S1')
    expect(st).toEqual({ resuming: true, error: '' })
    held.give(ok(running))
    expect(await done).toBe(true)
    expect(st).toEqual({ resuming: false, error: '' })
    expect(stateNow()).toBe('running')
  })

  it('asked again meanwhile: the same promise, one request', async () => {
    const held = later()
    answer(RESUME, held.reply)
    const first = startResume('local', 'S1')
    expect(startResume('local', 'S1')).toBe(first)
    await flushPromises()
    expect(posts()).toHaveLength(1)
    held.give(ok(running))
    await first
    void startResume('local', 'S1')
    expect(posts()).toHaveLength(2)
  })

  it('the same id on another machine is another conversation', async () => {
    machinesState.order = ['local', 'M1']
    const here = later()
    const there = later()
    answer(RESUME, here.reply)
    answer('POST /api/machines/M1/api/sessions/S1/resume', there.reply)
    const local = startResume('local', 'S1')
    expect(resumeState('M1', 'S1').resuming).toBe(false)
    const remote = startResume('M1', 'S1')
    expect(remote).not.toBe(local)
    expect(posts()).toHaveLength(2)
    there.give(refused)
    expect(await remote).toBe(false)
    expect(resumeState('M1', 'S1').error).not.toBe('')
    expect(resumeState('local', 'S1')).toEqual({ resuming: true, error: '' })
    here.give(ok(running))
    expect(await local).toBe(true)
  })

  it('refused: says why until tried again', async () => {
    const held = later()
    answer(RESUME, refused, held.reply)
    expect(await startResume('local', 'S1')).toBe(false)
    const st = resumeState('local', 'S1')
    expect(st).toEqual({ resuming: false, error: "Couldn't resume: boom" })
    const again = startResume('local', 'S1')
    expect(st).toEqual({ resuming: true, error: '' })
    held.give(ok(running))
    expect(await again).toBe(true)
  })

  it('gives the reason alone, too, until tried again', async () => {
    const held = later()
    answer(RESUME, refused, 'network-error', error(404, 'NOT_FOUND', 'gone'), held.reply)
    expect(resumeFailure('local', 'S1')).toBe('')
    await startResume('local', 'S1')
    expect(resumeFailure('local', 'S1')).toBe('boom')
    await startResume('local', 'S1')
    expect(resumeFailure('local', 'S1')).toBe(texts.unreachable)
    await startResume('local', 'S1')
    expect(resumeFailure('local', 'S1')).toBe('')

    sessionsState.sessions = [sessionOf('S1')]
    answer(RESUME, refused, held.reply)
    await startResume('local', 'S1')
    void startResume('local', 'S1')
    expect(resumeFailure('local', 'S1')).toBe('')
    held.give(refused)
    await flushPromises()
    resetSessions()
    expect(resumeFailure('local', 'S1')).toBe('')
  })

  it('gone: off the list, with no error', async () => {
    answer(RESUME, error(404, 'NOT_FOUND', 'gone'))
    expect(await startResume('local', 'S1')).toBe(false)
    expect(resumeState('local', 'S1')).toEqual({ resuming: false, error: '' })
    expect(sessionsState.sessions!.map((s) => s.id)).toEqual(['S2'])
  })

  it("the core not reached: no error here, the app says it can't", async () => {
    answer(RESUME, 'network-error')
    expect(await startResume('local', 'S1')).toBe(false)
    expect(resumeState('local', 'S1')).toEqual({ resuming: false, error: '' })
    expect(session.phase).toBe('unreachable')
    expect(stateNow()).toBe('ended')
  })

  it('tells the core which conversation it replaces', async () => {
    answer(RESUME, ok(running))
    await startResume('local', 'S1', { replaces: 'S2' })
    await startResume('local', 'S1')
    expect(posts().map((c) => JSON.parse(c.body!))).toEqual([{ replaces: 'S2' }, {}])
  })
})

describe('resuming in a team', () => {
  const TEAM = 'POST /api/teams/take-over'
  const lead = { session: 'L1', hub: 'H1', title: 'Ship v1', machine: 'OFFICE-PC' }
  const teamRunBy = (hub: string) => ({ hub, held: false, elsewhere: [] })
  const asked = () =>
    calls.filter((c) => c.method === 'POST').map((c) => [c.path, JSON.parse(c.body!)])
  const list = (...sessions: Session[]) => {
    sessionsState.sessions = sessions
    answer('GET /api/sessions', ok({ sessions, seq: 1, run: 'R' }))
  }
  const worker = (state: 'ended' | 'running') => sessionOf('S1', { state, lead })
  const leadRunBy = (hub: string) => sessionOf('L1', { team: teamRunBy(hub) })
  const place = { machine: 'local', id: 'S1' }

  beforeEach(() => {
    machinesState.localFeatures = ['session-teams']
    machinesState.hubId = 'H1'
  })

  it('takes over a team another Hub runs, and resumes in it (V15)', async () => {
    const held = later()
    answer(TEAM, held.reply)
    list(worker('ended'), leadRunBy('H9'))
    const done = startResume('local', 'S1')
    expect(resumeState('local', 'S1').resuming).toBe(true)
    answer('GET /api/sessions', ok({ sessions: [worker('running')], seq: 2, run: 'R' }))
    held.give(ok({ failed: [] }))
    expect(await done).toBe(true)
    expect(asked()).toEqual([['/api/teams/take-over', { session: place, resume: true }]])
    expect(stateNow()).toBe('running')
  })

  it('takes it over from its lead, too (V15)', async () => {
    answer(TEAM, ok({ failed: [] }))
    list(sessionOf('S1', { team: teamRunBy('H9') }))
    await startResume('local', 'S1')
    expect(asked()).toEqual([['/api/teams/take-over', { session: place, resume: true }]])
  })

  it('resumes only it when this Hub runs the team, there is none, or its lead is not seen (V15)', async () => {
    answer(RESUME, ok(running))
    for (const sessions of [
      [worker('ended'), leadRunBy('H1')],
      [sessionOf('S1', { team: teamRunBy('H1') })],
      [sessionOf('S1')],
      [worker('ended')],
    ]) {
      list(...sessions)
      await startResume('local', 'S1')
    }
    expect(asked()).toEqual(Array(4).fill(['/api/sessions/S1/resume', {}]))
  })

  it('restarting a conversation leaves its team where it is', async () => {
    answer(RESUME, ok(running))
    list(worker('ended'), leadRunBy('H9'))
    await startResume('local', 'S1', { staysInPlace: true })
    expect(asked()).toEqual([['/api/sessions/S1/resume', {}]])
  })

  it('still replaces the empty conversation it was picked in', async () => {
    answer(TEAM, ok({ failed: [] }))
    answer(RESUME, ok(running))
    list(worker('ended'), leadRunBy('H9'))
    await startResume('local', 'S1', { replaces: 'S2' })
    expect(asked()).toEqual([
      ['/api/teams/take-over', { session: place, resume: true }],
      ['/api/sessions/S1/resume', { replaces: 'S2' }],
    ])
  })

  it('is not resumed when the team could not be taken, and tries the same again', async () => {
    const lost = { session: { machine: 'm1', id: 'L1' }, title: 'Ship v1', message: 'No answer.' }
    answer(TEAM, ok({ failed: [lost] }))
    list(worker('ended'), leadRunBy('H9'))
    expect(await startResume('local', 'S1', { replaces: 'S2' })).toBe(false)
    expect(resumeState('local', 'S1').error).toBe(
      'Couldn\'t resume: Couldn\'t take over "Ship v1": No answer.',
    )
    expect(teamTasks.asked).toEqual([])
    await startResume('local', 'S1')
    const again = ['/api/teams/take-over', { session: place, resume: true }]
    expect(asked()).toEqual([again, again])
  })

  it('names the others that were not taken once it is resumed', async () => {
    const left = { session: { machine: 'm1', id: 'W2' }, title: 'Docs', message: 'No answer.' }
    answer(TEAM, ok({ failed: [left] }))
    list(worker('ended'), leadRunBy('H9'))
    answer('GET /api/sessions', ok({ sessions: [worker('running')], seq: 2, run: 'R' }))
    expect(await startResume('local', 'S1')).toBe(true)
    expect(teamTasks.asked).toMatchObject([{ kind: 'takeOver', failed: [left] }])
  })

  it('says who cannot be reached, or why it was not resumed', async () => {
    const unreachable = [{ session: { machine: null, id: 'W2' }, title: 'Docs', machine: 'laptop' }]
    const message = "Can't take over."
    const body = { error: { code: 'TEAM_UNREACHABLE', message }, unreachable }
    const failed = [{ session: place, title: 'S1', message: 'boom' }]
    answer(TEAM, { status: 409, body }, ok({ failed }))
    list(worker('ended'), leadRunBy('H9'))
    expect(await startResume('local', 'S1')).toBe(false)
    expect(resumeState('local', 'S1').error).toBe(
      "Can't take over the team. This Hub can't reach:\nDocs · laptop\nConnect that machine, or move the conversation out of the team on its own Hub.",
    )
    expect(await startResume('local', 'S1')).toBe(false)
    expect(resumeState('local', 'S1').error).toBe("Couldn't resume: boom")
  })
})

describe('what clears it', () => {
  it('signing out: an error goes', async () => {
    answer(RESUME, refused)
    await startResume('local', 'S1')
    const st = resumeState('local', 'S1')
    resetSessions()
    expect(st).toEqual({ resuming: false, error: '' })
    expect(resumeState('local', 'S1')).toBe(st)
  })

  it.each([
    ['resumed', ok(running)],
    ['refused', refused],
  ])('signing out: an answer that comes later (%s) leaves nothing', async (_, reply) => {
    const held = later()
    answer(RESUME, held.reply)
    const done = startResume('local', 'S1')
    resetSessions()
    expect(await done).toBe(false)
    expect(resumeState('local', 'S1')).toEqual({ resuming: false, error: '' })

    sessionsState.sessions = [sessionOf('S1')]
    const next = later()
    answer(RESUME, next.reply)
    const again = startResume('local', 'S1')
    held.give(reply)
    await flushPromises()
    expect(resumeState('local', 'S1')).toEqual({ resuming: true, error: '' })
    expect(stateNow()).toBe('ended')
    next.give(ok(running))
    expect(await again).toBe(true)
  })

  it('running after all, from elsewhere: the error does not come back when it ends', async () => {
    answer(RESUME, refused)
    await startResume('local', 'S1')
    const st = resumeState('local', 'S1')
    replaceSession(sessionOf('S1', { title: 'New' }))
    expect(st.error).not.toBe('')
    replaceSession(running)
    replaceSession(sessionOf('S1'))
    expect(st.error).toBe('')
  })
})
