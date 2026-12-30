// Restarting a conversation (PRD-54): what is asked of the core and when, whoever looks on.
import { flushPromises } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { ItemsView, Session } from '../src/api'
import { loadDraft } from '../src/draft'
import { lockState } from '../src/lock'
import { addFiles, pendingFiles } from '../src/pendingFiles'
import { addPictures, pendingPictures } from '../src/pendingPictures'
import { resetRestarts, restartBlock, restartSession, restartState } from '../src/restart'
import { session } from '../src/session'
import { sessionsOf } from '../src/sessions'
import { texts } from '../src/texts'
import { closeDialog, openProjectPlugins, ui } from '../src/ui'
import { activeTab, closeTab, openSession, setElsewhere, tabKey, tabs } from '../src/workspace/tabs'
import {
  answer,
  calls,
  error,
  FakeXhr,
  lastSocket,
  later,
  open,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { listed, plugin, viewOf } from './project-plugins-helpers'

useFakeCore()
afterEach(() => {
  resetRestarts()
  closeDialog()
  ui.inputFocus = null
})

const LIST = 'GET /api/plugins/sessions/S1'
const END = 'POST /api/sessions/S1/end'
const RESUME = 'POST /api/sessions/S1/resume'
const NEW = 'POST /api/sessions'
const DELETE = 'DELETE /api/sessions/S1'
const S1 = sessionOf('S1', { state: 'running', lastSentAt: 1 })
/** As one just opened, in which nothing was said. */
const EMPTY = sessionOf('S1', { state: 'running', title: '' })
const S2 = sessionOf('S2', { state: 'running', title: '' })
const ended = { status: 202, body: {} }
const ok = (body: unknown, status = 200) => ({ status, body })

let seq = 0
function event(type: string, data: unknown, id: string | null = 'S1') {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: id, data })
}
const now = async (over: Partial<Session>, s = S1) => {
  event('session.updated', { ...s, ...over })
  await settle()
}

/** Signed in on `s`, whose conversation is `view`, the events connected. */
async function shows(s: Session, view: Partial<ItemsView> = {}) {
  seq = 0
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', ok({ sessions: [s], seq: 0, run: 'R' }))
  answer('GET /api/sessions/S1/items', viewOf(s, view))
  answer('GET /api/sessions/S2/items', viewOf(S2, { items: [] }))
  answer(LIST, listed({ restart: true, plugins: [plugin('jira', { set: false })] }))
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
  calls.length = 0
}

const sent = () =>
  calls
    .filter((c) => c.method !== 'GET' && /^\/api\/sessions/.test(c.path))
    .map((c) => `${c.method} ${c.path}`)
const st = () => restartState('local', 'S1')
const shown = () => tabs.value.map((t) => (t.kind === 'session' ? t.id : t.path))
const listedIds = () => sessionsOf('local').sessions!.map((s) => s.id)
const input = () => wrapper.get<HTMLTextAreaElement>('[data-test=chat-input]')
async function openDialog() {
  openProjectPlugins('local', 'S1')
  await settle()
}

describe('restarts the conversation', () => {
  it('ends it, and resumes it only once it has ended', async () => {
    await shows(S1)
    const ending = later()
    const resuming = later()
    answer(END, ending.reply)
    answer(RESUME, resuming.reply)
    const done = restartSession('local', 'S1')
    void restartSession('local', 'S1')
    expect(st()).toMatchObject({ restarting: true, error: '' })
    ending.give(ended)
    await settle()
    // Another change of it is not its end.
    await now({ title: 'New' })
    expect(sent()).toEqual([END])
    await now({ state: 'ended' })
    expect(sent()).toEqual([END, RESUME])
    expect(st().restarting).toBe(true)
    resuming.give(ok(S1))
    await done
    expect(st()).toMatchObject({ restarting: false, error: '' })
    expect(shown()).toEqual(['S1'])
  })

  it('its end can come before the answer', async () => {
    await shows(S1)
    const ending = later()
    answer(END, ending.reply)
    answer(RESUME, ok(S1))
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    expect(sent()).toEqual([END])
    ending.give(ended)
    await done
    expect(sent()).toEqual([END, RESUME])
  })

  it('removed meanwhile: nothing more', async () => {
    await shows(S1)
    answer(END, ended)
    const done = restartSession('local', 'S1')
    await settle()
    event('session.removed', {})
    await done
    expect(sent()).toEqual([END])
    expect(st()).toMatchObject({ restarting: false, error: '' })
  })
})

describe('goes on without the dialog', () => {
  it('closed and opened again', async () => {
    await shows(S1)
    await openDialog()
    const resuming = later()
    answer(END, ended)
    answer(RESUME, resuming.reply)
    const button = () => wrapper.get('[data-test=restart-conversation]')
    await button().trigger('click')
    await settle()
    closeDialog()
    await settle()
    await now({ state: 'ended' })
    expect(sent()).toEqual([END, RESUME])
    await openDialog()
    expect(button().text()).toBe('Restarting…')
    answer(LIST, listed())
    resuming.give(ok(S1))
    await settle()
    expect(wrapper.find('[data-test=restart-conversation]').exists()).toBe(false)
  })

  it('while the page is locked: resumed once unlocked', async () => {
    await shows(S1)
    answer(END, ended)
    answer(RESUME, ok(S1))
    void restartSession('local', 'S1')
    await settle()
    lastSocket().serverClose(4423)
    await settle()
    expect(sessionsOf('local').sessions).toBeNull()
    expect(st().restarting).toBe(true)
    expect(sent()).toEqual([END])

    const over = { ...S1, state: 'ended' as const }
    answer('GET /api/sessions', ok({ sessions: [over], seq: 9, run: 'R' }))
    lockState.locked = false
    await settle()
    expect(sent()).toEqual([END, RESUME])
    expect(st()).toMatchObject({ restarting: false, error: '' })
  })
})

describe('what fails', () => {
  it('ending it: it runs on', async () => {
    await shows(S1)
    answer(END, error(502, 'AGENT_FAILED', 'boom'))
    await restartSession('local', 'S1')
    expect(st()).toMatchObject({ restarting: false, error: "Couldn't restart: boom" })
    expect(sent()).toEqual([END])
  })

  it('resuming it: tried again, it is only resumed', async () => {
    await shows(S1)
    answer(END, ended)
    answer(RESUME, error(424, 'AGENT_START_FAILED', 'boom'), ok(S1))
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    await done
    expect(st().error).toBe("Couldn't restart: boom")
    await restartSession('local', 'S1')
    expect(sent()).toEqual([END, RESUME, RESUME])
    expect(st().error).toBe('')
  })

  it('resuming it, and then it is resumed elsewhere: nothing to say', async () => {
    await shows(S1)
    answer(END, ended)
    answer(RESUME, error(424, 'AGENT_START_FAILED', 'boom'))
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    await done
    event('session.updated', S1)
    event('session.updated', { ...S1, state: 'ended' })
    await settle()
    expect(st().error).toBe('')
  })

  it('reaching the core', async () => {
    await shows(S1)
    answer(END, 'network-error')
    await restartSession('local', 'S1')
    expect(st().error).toBe(`Couldn't restart: ${texts.unreachable}`)
    // The lists are read again then.
    session.phase = 'ready'
    await settle()
    answer(END, ended)
    answer(RESUME, 'network-error')
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    await done
    expect(st().error).toBe(`Couldn't restart: ${texts.unreachable}`)
  })
})

describe('keeps the mode and the model', () => {
  const modes = [{ id: 'auto', name: 'Auto' }, { id: 'plan', name: 'Plan' }]
  const models = [{ id: 'm1', name: 'Model one' }, { id: 'm2', name: 'Model two' }]
  const MODE = 'PUT /api/sessions/S1/mode'
  const MODEL = 'PUT /api/sessions/S1/model'
  const chosen = { modes, models, mode: 'plan', model: 'm2' }
  const fresh = { modes, models, mode: 'auto', model: 'm1' }
  const NOTES = [
    "Restarted, but couldn't set the mode back to Plan: no plan",
    "Restarted, but couldn't set the model back to Model two: no model",
  ].join('\n')
  const puts = () => calls.filter((c) => c.method === 'PUT').map((c) => JSON.parse(c.body!))
  const has = (test: string) => wrapper.find(`[data-test=${test}]`).exists()
  const textOf = (test: string) => wrapper.get(`[data-test=${test}]`).element.textContent!.trim()

  function refuseBoth(id = 'S1') {
    answer(`PUT /api/sessions/${id}/mode`, error(409, 'REJECTED', 'no plan'))
    answer(`PUT /api/sessions/${id}/model`, error(409, 'REJECTED', 'no model'))
  }
  /** S1, which had `chosen`, is restarted and has `after`. */
  async function restarts(after: Partial<ItemsView>) {
    answer(END, ended)
    answer(RESUME, ok(S1))
    answer(LIST, listed())
    const done = restartSession('local', 'S1')
    await settle()
    answer('GET /api/sessions/S1/items', viewOf(S1, after))
    await now({ state: 'ended' })
    return done
  }

  it('sets them again, the mode first, and is restarting until then', async () => {
    await shows(S1, chosen)
    const slow = later()
    answer(MODE, slow.reply)
    answer(MODEL, ok({ model: 'm2' }))
    const done = restarts(fresh)
    await settle()
    expect(puts()).toEqual([{ mode: 'plan' }])
    expect(st().restarting).toBe(true)
    slow.give(ok({ mode: 'plan' }))
    await done
    expect(puts()).toEqual([{ mode: 'plan' }, { model: 'm2' }])
    expect(st()).toEqual({ restarting: false, error: '', note: '', noteBelow: '' })
  })

  describe('and the effort', () => {
    const EFFORT = 'PUT /api/sessions/S1/effort'
    const ITEMS = 'GET /api/sessions/S1/items'
    const low = { id: 'low', name: 'Low' }
    const high = { id: 'high', name: 'High' }
    const max = { id: 'max', name: 'Max' }
    const had = { ...chosen, mode: 'auto', efforts: [low, high], effort: 'high' }
    /** As it starts: with the first model, and that one's efforts. */
    const started = { ...fresh, efforts: [low, max], effort: 'max' }

    /** Restarts S1, which had `had`; once the model is set again, it has `then`. */
    async function restartsTo(then: Partial<ItemsView>) {
      await shows(S1, had)
      const set = later()
      answer(MODEL, set.reply)
      const done = restarts(started)
      await settle()
      expect(puts()).toEqual([{ model: 'm2' }])
      answer(ITEMS, viewOf(S1, { ...fresh, model: 'm2', ...then }))
      set.give(ok({ model: 'm2' }))
      await done
      await settle()
    }

    it('after the model, by the efforts of that model', async () => {
      answer(EFFORT, ok({ effort: 'high' }))
      // Not known yet which one is in use.
      await restartsTo({ efforts: [low, high], effort: null })
      expect(puts()).toEqual([{ model: 'm2' }, { effort: 'high' }])
      expect(has('send-error')).toBe(false)
    })

    it('not when the model brought it back', async () => {
      await restartsTo({ efforts: [low, high], effort: 'high' })
      expect(puts()).toEqual([{ model: 'm2' }])
      expect(has('send-error')).toBe(false)
    })

    it('not one that was only shown: the agent chose it by itself, and does again', async () => {
      const own = { modes, models, mode: 'auto', model: 'm1', efforts: [low, high], effort: 'low' }
      await shows(S1, own)
      await restarts(own)
      await settle()
      expect(puts()).toEqual([])
      expect(has('send-error')).toBe(false)
    })

    it('says so when what it has now cannot be read, and sends none', async () => {
      await shows(S1, { ...had, model: null })
      answer(END, ended)
      answer(RESUME, ok(S1))
      answer(LIST, listed())
      const done = restartSession('local', 'S1')
      await settle()
      answer(ITEMS, error(409, 'REJECTED', 'boom'))
      answer(MODE, ok({ mode: 'auto' }))
      await now({ state: 'ended' })
      await done
      await settle()
      expect(puts()).toEqual([{ mode: 'auto' }])
      expect(textOf('send-error')).toBe("Restarted, but couldn't set the effort back to High: boom")
    })

    it('says so when it is not offered any more', async () => {
      await restartsTo({ efforts: [low], effort: 'low' })
      expect(puts()).toEqual([{ model: 'm2' }])
      expect(textOf('send-error')).toBe(
        "Restarted, but couldn't set the effort back to High: The agent doesn't offer it any more.",
      )
    })

    it('says so when the agent refuses it, with the model unchanged', async () => {
      await shows(S1, { ...had, model: 'm1' })
      answer(EFFORT, error(424, 'AGENT_REJECTED', 'no effort'))
      await restarts({ ...fresh, efforts: [low, high], effort: 'low' })
      await settle()
      expect(puts()).toEqual([{ effort: 'high' }])
      expect(textOf('send-error')).toBe(
        "Restarted, but couldn't set the effort back to High: no effort",
      )
    })
  })

  it.each<[string, Partial<ItemsView>, Partial<ItemsView>]>([
    ['the same ones', chosen, chosen],
    ['ones not known', { ...chosen, mode: null, model: null }, fresh],
  ])('sends nothing for %s', async (_, before, after) => {
    await shows(S1, before)
    await restarts(after)
    expect(puts()).toEqual([])
    expect(st().noteBelow).toBe('')
  })

  it('also when only the second try resumes it', async () => {
    await shows(S1, chosen)
    answer(END, ended)
    answer(RESUME, error(424, 'AGENT_START_FAILED', 'boom'), ok(S1))
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    await done
    expect(puts()).toEqual([])
    answer('GET /api/sessions/S1/items', viewOf(S1, fresh))
    answer(MODE, ok({ mode: 'plan' }))
    answer(MODEL, ok({ model: 'm2' }))
    await restartSession('local', 'S1')
    expect(puts()).toEqual([{ mode: 'plan' }, { model: 'm2' }])
  })

  it('says in the dialog what it could not set, until that is closed', async () => {
    await shows(S1, chosen)
    await openDialog()
    refuseBoth()
    await restarts(fresh)
    await settle()
    expect(sessionsOf('local').sessions![0]!.state).toBe('running')
    expect(textOf('restart-error')).toBe(NOTES)
    expect(has('restart-conversation')).toBe(false)
    closeDialog()
    await settle()
    expect(has('send-error')).toBe(false)
    await openDialog()
    expect(has('restart-error')).toBe(false)
  })

  it('says it under the field when the dialog is closed already', async () => {
    await shows(S1, chosen)
    refuseBoth()
    await restarts(fresh)
    await settle()
    expect(textOf('send-error')).toBe(NOTES)
    expect(st().noteBelow).toBe('')
  })

  it('does not ask for what is not offered any more', async () => {
    await shows(S1, chosen)
    await restarts({ modes: [modes[0]!], models, mode: 'auto', model: 'm2' })
    await settle()
    expect(puts()).toEqual([])
    expect(textOf('send-error')).toBe(
      "Restarted, but couldn't set the mode back to Plan: The agent doesn't offer it any more.",
    )
  })

  it('in place of an empty one: before its tab is shown', async () => {
    await shows(EMPTY, { ...chosen, items: [] })
    await openDialog()
    answer(NEW, ok(S2, 201))
    answer(DELETE, { status: 204 })
    answer('GET /api/sessions/S2/items', viewOf(S2, { ...fresh, items: [] }))
    const slow = later()
    answer('PUT /api/sessions/S2/mode', slow.reply)
    answer('PUT /api/sessions/S2/model', error(409, 'REJECTED', 'no model'))
    const done = restartSession('local', 'S1')
    await settle()
    expect(puts()).toEqual([{ mode: 'plan' }])
    expect(shown()).toEqual(['S1'])
    expect(ui.dialog).toBe('projectPlugins')
    slow.give(ok({ mode: 'plan' }))
    await done
    await settle()
    expect(shown()).toEqual(['S2'])
    expect(ui.dialog).toBe('none')
    expect(textOf('send-error')).toBe(
      "Restarted, but couldn't set the model back to Model two: no model",
    )
    expect(document.activeElement).toBe(input().element)
  })

  describe('locked meanwhile, they are set once unlocked', () => {
    const lock = async () => {
      lastSocket().serverClose(4423)
      await settle()
    }
    const unlock = async (...sessions: Session[]) => {
      answer('GET /api/sessions', ok({ sessions, seq: 9, run: 'R' }))
      lockState.locked = false
      await settle()
    }
    const locked = error(423, 'LOCKED', 'Locked.')

    it('while it is resumed', async () => {
      await shows(S1, chosen)
      answer(END, ended)
      const lost = later()
      answer(RESUME, lost.reply, ok(S1))
      const done = restartSession('local', 'S1')
      await now({ state: 'ended' })
      await lock()
      lost.give(ok(S1))
      await settle()
      expect(puts()).toEqual([])
      expect(st().restarting).toBe(true)
      answer('GET /api/sessions/S1/items', viewOf(S1, fresh))
      answer(MODE, ok({ mode: 'plan' }))
      answer(MODEL, ok({ model: 'm2' }))
      await unlock(S1)
      await done
      expect(puts()).toEqual([{ mode: 'plan' }, { model: 'm2' }])
      expect(st()).toEqual({ restarting: false, error: '', note: '', noteBelow: '' })
    })

    it('while they are set', async () => {
      await shows(S1, chosen)
      answer(MODE, locked, ok({ mode: 'plan' }))
      answer(MODEL, ok({ model: 'm2' }))
      const done = restarts(fresh)
      await settle()
      expect(lockState.locked).toBe(true)
      expect(puts()).toEqual([{ mode: 'plan' }])
      await unlock(S1)
      await done
      expect(puts()).toEqual([{ mode: 'plan' }, { mode: 'plan' }, { model: 'm2' }])
      expect(st().noteBelow).toBe('')
    })

    it('while an empty one is replaced: nothing is done by halves', async () => {
      // As in the app, where other windows are asked for the tab first.
      setElsewhere(async () => false)
      try {
        await shows(EMPTY, { ...chosen, items: [] })
        const adding = later()
        answer(NEW, adding.reply)
        answer(DELETE, { status: 204 })
        answer('GET /api/sessions/S2/items', viewOf(S2, { ...fresh, items: [] }))
        answer('PUT /api/sessions/S2/mode', ok({ mode: 'plan' }))
        answer('PUT /api/sessions/S2/model', ok({ model: 'm2' }))
        await input().setValue('half a message')
        const done = restartSession('local', 'S1')
        await lock()
        adding.give(ok(S2, 201))
        await settle()
        expect(sent()).toEqual([NEW])
        await unlock(S2, EMPTY)
        await done
        await settle()
        expect(puts()).toEqual([{ mode: 'plan' }, { model: 'm2' }])
        expect(sent()).toContain(DELETE)
        expect(shown()).toEqual(['S2'])
        expect(listedIds()).toEqual(['S2'])
        expect(input().element.value).toBe('half a message')
      } finally {
        setElsewhere(null)
      }
    })
  })

  it('the answer to the resume was lost after it was seen to run: they are set', async () => {
    await shows(S1, chosen)
    answer(END, ended)
    const lost = later()
    answer(RESUME, lost.reply)
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    await now({})
    answer('GET /api/sessions/S1/items', viewOf(S1, fresh))
    answer(MODE, ok({ mode: 'plan' }))
    answer(MODEL, ok({ model: 'm2' }))
    lost.give({ status: 500 })
    await done
    expect(puts()).toEqual([{ mode: 'plan' }, { model: 'm2' }])
    expect(st().error).toBe('')
  })

  it.each([
    ['', false],
    [', once unlocked', true],
  ])('the answer to the resume was lost, but it runs: they are set%s', async (_, locks) => {
    await shows(S1, chosen)
    answer(END, ended)
    answer(RESUME, 'network-error')
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    await done
    expect(st().error).not.toBe('')
    if (locks) {
      lockState.locked = true
      await settle()
      lockState.locked = false
    }
    session.phase = 'ready'
    answer('GET /api/sessions/S1/items', viewOf(S1, fresh))
    answer(MODE, ok({ mode: 'plan' }))
    answer(MODEL, ok({ model: 'm2' }))
    answer('GET /api/sessions', ok({ sessions: [S1], seq: 9, run: 'R' }))
    await settle()
    expect(puts()).toEqual([{ mode: 'plan' }, { model: 'm2' }])
    expect(st()).toEqual({ restarting: false, error: '', note: '', noteBelow: '' })
  })

  it('refused, and then resumed elsewhere: left as they are there', async () => {
    await shows(S1, chosen)
    answer(END, ended)
    answer(RESUME, error(424, 'AGENT_START_FAILED', 'boom'))
    const done = restartSession('local', 'S1')
    await now({ state: 'ended' })
    await done
    await now({})
    expect(puts()).toEqual([])
  })

  it('forgets them on signing out', async () => {
    await shows(S1, chosen)
    const slow = later()
    answer(MODE, slow.reply)
    const done = restarts(fresh)
    await settle()
    session.signedIn = false
    await settle()
    slow.give(error(409, 'REJECTED', 'no plan'))
    await done
    expect(puts()).toEqual([{ mode: 'plan' }])
    expect(st()).toEqual({ restarting: false, error: '', note: '', noteBelow: '' })
  })
})

it('signing out forgets it', async () => {
  await shows(S1)
  answer(END, ended)
  const done = restartSession('local', 'S1')
  await settle()
  session.signedIn = false
  await settle()
  await done
  expect(st()).toMatchObject({ restarting: false, error: '' })
  expect(sent()).toEqual([END])
})

describe('when it cannot', () => {
  const item = { type: 'user' as const, text: 'hi' }
  const request = { requestId: 'r1', kind: 'permission' as const, title: 'Run', body: null, options: [] }
  const task = { id: 't1', kind: 'command', title: 'x' }
  const compaction = { type: 'compaction', trigger: 'auto', state: 'pending' }
  it.each<[string | null, Partial<Session>, Record<string, unknown>]>([
    [null, {}, {}],
    // The turn goes on while the agent waits.
    ['question', { turnRunning: true }, { pending: [request], turnRunning: true }],
    ['question', { state: 'waiting', turnRunning: true }, { turnRunning: true }],
    ['working', { turnRunning: true }, { queued: [{ queueId: 'p1', text: 'x' }] }],
    ['working', {}, { items: [item, compaction] }],
    ['queued', { background: [task] as never }, { queued: [{ queueId: 'p1', text: 'x', deferred: true }] }],
    ['background', { background: [task] as never }, {}],
    ['unsaid', { lastSentAt: null }, { items: [] }],
    ['unsaid', { lastSentAt: null, title: '', pinnedAt: 5 }, { items: [] }],
    [null, { lastSentAt: null, title: '' }, { items: [] }],
    // Something was said in it, though the agent could not read it back.
    [null, { title: '' }, { items: [] }],
    ['loading', {}, { unavailable: true }],
  ])('%s: %j %j', async (why, over, view) => {
    await shows({ ...S1, ...over }, view as Partial<ItemsView>)
    expect(restartBlock('local', 'S1')).toBe(why)
    if (why === null) return
    await restartSession('local', 'S1')
    expect(sent()).toEqual([])
  })

  it('what is in it is not read yet', async () => {
    await shows(S1)
    expect(restartBlock('local', 'S9')).toBe('loading')
  })
})

describe('restarts an empty conversation', () => {
  it('a new one takes its place', async () => {
    await shows(EMPTY, { items: [] })
    await openDialog()
    const adding = later()
    answer(NEW, adding.reply)
    answer(DELETE, { status: 204 })
    // Typed just now: not kept as a draft yet.
    await input().setValue('half a message')
    await wrapper.get('[data-test=restart-conversation]').trigger('click')
    await settle()
    expect(wrapper.get('[data-test=restart-conversation]').text()).toBe('Restarting…')
    expect(sent()).toEqual([NEW])
    const asked = calls.find((c) => c.path === '/api/sessions' && c.method === 'POST')
    expect(JSON.parse(asked!.body!)).toEqual({ agentId: 'A1', cwd: '/w', text: '' })
    expect(shown()).toEqual(['S1'])
    adding.give(ok(S2, 201))
    await settle()
    expect(sent()).toEqual([NEW, DELETE])
    expect(shown()).toEqual(['S2'])
    expect(activeTab.value).toMatchObject({ id: 'S2' })
    expect(listedIds()).toEqual(['S2'])
    expect(ui.dialog).toBe('none')
    expect(input().element.value).toBe('half a message')
    expect(loadDraft('local/S1')).toBeNull()
    expect(document.activeElement).toBe(input().element)
  })

  it('pictures and files added meanwhile go along, also one still being uploaded', async () => {
    await shows(EMPTY, { items: [] })
    vi.stubGlobal('XMLHttpRequest', FakeXhr)
    const adding = later()
    answer(NEW, adding.reply)
    answer(DELETE, { status: 204 })
    const done = restartSession('local', 'S1')
    addPictures('local/S1', 'local', [new File(['x'], 'a.png', { type: 'image/png' })])
    addFiles('local/S1', 'local', ['/w/a.log'])
    adding.give(ok(S2, 201))
    await done
    expect(pendingFiles('local/S2')).toEqual(['/w/a.log'])
    expect(pendingPictures('local/S1')).toEqual([])
    expect(pendingPictures('local/S2').map((p) => p.name)).toEqual(['a.png'])
    // It went on: made ready, or failed as jsdom cannot open it.
    await vi.waitFor(() => {
      const [p] = pendingPictures('local/S2')
      expect(p!.state === 'failed' || p!.content !== null).toBe(true)
    })
  })

  it.each([
    ['at another tab by then', false, ['S2', 'S3']],
    ['and its tab closed by then', true, ['S3']],
  ])('the user %s: they stay there', async (_, closes, open) => {
    await shows(EMPTY, { items: [] })
    const S3 = sessionOf('S3', { state: 'running', lastSentAt: 1 })
    answer('GET /api/sessions/S3/items', viewOf(S3))
    event('session.added', S3, 'S3')
    await settle()
    const adding = later()
    answer(NEW, adding.reply)
    answer(DELETE, { status: 204 })
    const done = restartSession('local', 'S1')
    openSession('local', 'S3')
    await settle()
    if (closes) {
      await closeTab(tabKey(tabs.value.find((t) => t.kind === 'session' && t.id === 'S1')!))
      await settle()
    }
    input().element.focus()
    adding.give(ok(S2, 201))
    await done
    await settle()
    expect(activeTab.value).toMatchObject({ id: 'S3' })
    expect(shown()).toEqual(open)
    expect(document.activeElement).toBe(input().element)
    expect(ui.inputFocus).toBeNull()
    expect(listedIds()).toEqual(['S3', 'S2'])
  })

  it('a new one cannot be opened: the old one runs on', async () => {
    await shows(EMPTY, { items: [] })
    await openDialog()
    answer(NEW, error(424, 'AGENT_START_FAILED', 'boom'))
    await wrapper.get('[data-test=restart-conversation]').trigger('click')
    await settle()
    expect(sent()).toEqual([NEW])
    expect(listedIds()).toEqual(['S1'])
    expect(ui.dialog).toBe('projectPlugins')
    expect(wrapper.get('[data-test=restart-error]').text()).toBe("Couldn't restart: boom")
    expect(wrapper.get('[data-test=restart-conversation]').text()).toBe('Restart conversation')
  })

  it('the old one cannot be removed: it stays on the list', async () => {
    await shows(EMPTY, { items: [] })
    answer(NEW, ok(S2, 201))
    answer(DELETE, error(500, 'INTERNAL', 'boom'))
    await restartSession('local', 'S1')
    await flushPromises()
    expect(shown()).toEqual(['S2'])
    expect(listedIds()).toEqual(['S2', 'S1'])
    expect(st().error).toBe('')
  })

  it('something said meanwhile: it stays, and the new one goes', async () => {
    await shows(EMPTY, { items: [] })
    const adding = later()
    answer(NEW, adding.reply)
    answer('DELETE /api/sessions/S2', { status: 204 })
    const done = restartSession('local', 'S1')
    event('session.user_message', { queueId: 'p1', text: 'hi' })
    adding.give(ok(S2, 201))
    await done
    expect(sent()).toEqual([NEW, 'DELETE /api/sessions/S2'])
    expect(shown()).toEqual(['S1'])
    expect(listedIds()).toEqual(['S1'])
  })

  it.each([
    ['a name', { title: 'Mine' }],
    ['a pin', { pinnedAt: 5 }],
  ])('not one with %s', async (_, over) => {
    await shows({ ...EMPTY, ...over }, { items: [] })
    await openDialog()
    const button = wrapper.get<HTMLButtonElement>('[data-test=restart-conversation]')
    expect(button.element.disabled).toBe(true)
    expect(wrapper.get('[data-test=restart-why]').text()).toBe('Send a message first.')
  })
})
