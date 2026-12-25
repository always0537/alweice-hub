// The plugins of a conversation's project (PRD-54 I3): the requests, and when what was read is
// read again.
import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SLOW_TIMEOUT_MS } from '../src/api'
import { startEvents, stopEvents } from '../src/events'
import {
  followProjectPlugins,
  listProjectPlugins,
  type ProjectPlugin,
  type ProjectPluginList,
  type ProjectPluginsFollowed,
  setProjectPlugin,
} from '../src/projectPlugins'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { answer, calls, error, lastSocket, later, useFakeCore } from './harness'

useFakeCore()

const LIST = 'GET /api/plugins/sessions/S1'
const REMOTE_LIST = 'GET /api/machines/m1/api/plugins/sessions/S1'
const JIRA = 'PUT /api/plugins/sessions/S1/jira'

const plugin = (name: string, over: Partial<ProjectPlugin> = {}): ProjectPlugin => ({
  name,
  description: null,
  version: '1.0.0',
  skills: 1,
  mcpServers: 0,
  claudeOnlyText: false,
  default: 'on',
  set: null,
  blocked: null,
  ...over,
})
const listed = (over: Partial<ProjectPluginList> = {}) => ({
  status: 200,
  body: {
    project: { name: 'hub', root: '/w' },
    projectError: null,
    agent: { id: 'A1', name: 'work', available: true, reason: null, error: null },
    plugins: [plugin('jira')],
    restart: false,
    ...over,
  },
})
const changedTo = (set: boolean | null, restart: boolean) => ({
  status: 200,
  body: { set, restart },
})
const asked = () => calls.map((c) => `${c.method} ${c.path}`)

describe('calls', () => {
  it.each([
    ['local', ''],
    ['m 1', '/api/machines/m%201'],
  ])('go to machine %s', async (m, prefix) => {
    const timer = vi.spyOn(globalThis, 'setTimeout')
    const list = `${prefix}/api/plugins/sessions/S%2F1`
    answer(`GET ${list}`, listed())
    expect(await listProjectPlugins(m, 'S/1')).toEqual(listed().body)
    expect(timer.mock.calls[0]![1]).toBe(SLOW_TIMEOUT_MS)

    answer(`PUT ${list}/a%2Fb%20c`, changedTo(true, true))
    for (const on of [true, false, null]) {
      timer.mockClear()
      const got = await setProjectPlugin(m, 'S/1', 'a/b c', on)
      expect(got).toEqual({ set: true, restart: true })
      expect(JSON.parse(calls.at(-1)!.body!)).toEqual({ on })
      expect(timer.mock.calls[0]![1]).toBe(SLOW_TIMEOUT_MS)
    }
    timer.mockRestore()
  })
})

describe('following a project', () => {
  let followed: ProjectPluginsFollowed
  let seq = 0

  beforeEach(() => {
    seq = 0
    session.signedIn = true
    startEvents(0, 'R')
    lastSocket().serverOpen()
  })
  afterEach(() => {
    followed.stop()
    stopEvents()
  })

  function send(type: string, data: unknown, machine = 'local') {
    lastSocket().serverSend({ machine, seq: ++seq, type, session: null, data })
  }
  const changed = (done: boolean, machine = 'local') => send('plugins.changed', { done }, machine)

  async function follow(m = 'local') {
    followed = followProjectPlugins(m, 'S1')
    await flushPromises()
    calls.length = 0
    return followed.state
  }

  describe('events', () => {
    it('reads again once something is done, not before', async () => {
      answer(LIST, listed())
      const state = await follow()
      changed(false)
      await flushPromises()
      expect(asked()).toEqual([])

      answer(LIST, listed({ plugins: [plugin('docs')] }))
      changed(true)
      await flushPromises()
      expect(asked()).toEqual([LIST])
      expect(state.list!.plugins.map((p) => p.name)).toEqual(['docs'])
    })

    it('reads once more for all that came while it was reading', async () => {
      answer(LIST, listed())
      await follow()
      const first = later()
      answer(LIST, first.reply, listed())
      for (let i = 0; i < 4; i++) changed(true)
      await flushPromises()
      expect(asked()).toEqual([LIST])
      first.give(listed())
      await flushPromises()
      expect(asked()).toEqual([LIST, LIST])
    })

    it("takes only its own machine's", async () => {
      answer(LIST, listed())
      await follow()
      changed(true, 'm1')
      send('agent.changed', { done: true })
      await flushPromises()
      expect(asked()).toEqual([])
      followed.stop()

      answer(REMOTE_LIST, listed())
      await follow('m1')
      changed(true)
      await flushPromises()
      expect(asked()).toEqual([])
      changed(true, 'm1')
      await flushPromises()
      expect(asked()).toEqual([REMOTE_LIST])
    })

    it('does nothing once stopped, nor takes a late answer', async () => {
      const first = later()
      answer(LIST, first.reply)
      const state = await follow()
      followed.stop()
      first.give(listed())
      changed(true)
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([])
      expect(state.list).toBeNull()
    })
  })

  describe('reads again after a gap', () => {
    it('of this machine', async () => {
      answer(LIST, listed())
      await follow()
      send('machine.resync', { id: 'm1' })
      await flushPromises()
      expect(asked()).toEqual([])
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([LIST])
    })

    it('of another machine', async () => {
      answer(REMOTE_LIST, listed())
      await follow('m1')
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([])
      send('machine.resync', { id: 'm1' })
      await flushPromises()
      expect(asked()).toEqual([REMOTE_LIST])
    })

    it('and keeps what it has when that fails', async () => {
      answer(LIST, listed(), 'network-error')
      const state = await follow()
      send('resync', {})
      await flushPromises()
      expect(asked()).toEqual([LIST])
      expect(state.list).toEqual(listed().body)
      expect(state.error).toBeNull()
      expect(session.phase).not.toBe('unreachable')
    })
  })

  it('says why there is no list until it is read', async () => {
    answer(LIST, error(500, 'INTERNAL', 'boom'), 'network-error', listed())
    const state = await follow()
    expect(state.error).toBe('boom')
    await followed.retry()
    expect(state.error).toBe(texts.unreachable)
    await followed.retry()
    expect(state.error).toBeNull()
    expect(state.list).not.toBeNull()
  })

  it('an older reading does not undo a change', async () => {
    answer(LIST, listed())
    const state = await follow()
    const older = later()
    const newer = later()
    answer(LIST, older.reply, newer.reply)
    changed(true)
    answer(JIRA, changedTo(false, true))
    await followed.change('jira', false)
    expect(state.list).toMatchObject({ plugins: [{ set: false }], restart: true })
    older.give(listed())
    await flushPromises()
    expect(state.list).toMatchObject({ plugins: [{ set: false }], restart: true })
    expect(asked()).toEqual([LIST, JIRA, LIST])
    newer.give(listed({ plugins: [plugin('jira', { set: false })], restart: true }))
    await flushPromises()
    expect(state.list).toMatchObject({ plugins: [{ set: false }], restart: true })
    expect(asked()).toHaveLength(3)
  })

  it('an older reading does not say whether a conversation resumed since needs a restart', async () => {
    answer(LIST, listed({ restart: true }))
    const state = await follow()
    const older = later()
    answer(LIST, older.reply, listed())
    changed(true)
    followed.runChanged(false)
    expect(state.list!.restart).toBe(false)
    followed.runChanged(true)
    older.give(listed({ restart: true }))
    await flushPromises()
    expect(state.list!.restart).toBe(false)
    expect(asked()).toEqual([LIST, LIST])
  })

  it('a change that fails says why, unless the plugin is gone', async () => {
    answer(LIST, listed())
    const state = await follow()
    const slow = later()
    answer(JIRA, slow.reply)
    const done = followed.change('jira', false)
    void followed.change('jira', true)
    expect(state.changes.get('jira')).toEqual({ busy: true, error: null })
    expect(asked()).toEqual([JIRA])
    slow.give(error(500, 'INTERNAL', 'disk full'))
    await done
    expect(state.changes.get('jira')).toEqual({ busy: false, error: 'disk full' })
    expect(state.list!.plugins[0]!.set).toBeNull()

    calls.length = 0
    answer(JIRA, error(404, 'NOT_FOUND', 'Not found.'))
    answer(LIST, listed({ plugins: [] }))
    await followed.change('jira', false)
    expect(asked()).toEqual([JIRA, LIST])
    expect(state.changes.get('jira')).toEqual({ busy: false, error: null })
    expect(state.list!.plugins).toEqual([])
  })
})
