// The state of resuming a conversation, kept outside the windows that show it (PRD-48).
import { flushPromises } from '@vue/test-utils'
import { beforeEach, describe, expect, it } from 'vitest'
import { machinesState } from '../src/machines'
import { resumeFailure, resumeState, startResume } from '../src/resume'
import { session } from '../src/session'
import { replaceSession, resetSessions, sessionsState } from '../src/sessions'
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

    // Signed in again, and resuming it again: the old answer is not this one's.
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
    // Another change of it leaves the error.
    replaceSession(sessionOf('S1', { title: 'New' }))
    expect(st.error).not.toBe('')
    replaceSession(running)
    replaceSession(sessionOf('S1'))
    expect(st.error).toBe('')
  })
})
