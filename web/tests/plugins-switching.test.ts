// The plugins page (PRD-63): a switch changes when it is pressed, and is taken back when that fails.
import { describe, expect, it } from 'vitest'
import type { Plugin, PluginJob } from '../src/plugins'
import { answer, error, later, openSection, settle } from './harness'
import {
  accepted,
  agent,
  answerHub,
  change,
  changes,
  dialog,
  event,
  failed,
  found,
  goTo,
  hub,
  installed,
  isOff,
  job,
  JOBS,
  LIST,
  noteOf,
  notesOf,
  openPlugins,
  outside,
  sent,
  states,
  switchOf,
  two,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const KEY = 'PUT /api/plugins/installed/jira/agents/A1'
const jira = (state: 'on' | 'off' | 'cant_use' | 'unknown', over: Partial<Plugin> = {}) =>
  installed('jira', { agents: states(state, 'on'), ...over })
const turning = (kind: 'turn_on' | 'turn_off', over: Partial<PluginJob> = {}) =>
  job({ kind, plugin: 'jira', marketplace: 'M1', agent: 'A1', step: 'changing', ...over })
const turnFailed = (kind: 'turn_on' | 'turn_off', message: string, id = 'J1') =>
  failed('AGENTS_FAILED', '', {
    ...turning(kind),
    id,
    state: 'failed',
    step: null,
    error: { code: 'AGENTS_FAILED', message: '' },
    failures: [{ agent: 'A1', message }],
  })
const start = (state: 'on' | 'off' = 'on') => openPlugins({ agents: two, plugins: [jira(state)] })
const chip = () => switchOf('jira', 'A1')
/** Whether it shows as on, and as busy. */
const looks = () => [
  chip().attributes('aria-checked') === 'true',
  chip().attributes('aria-busy') === 'true',
]
const pressIt = async () => {
  await chip().trigger('click')
  await settle()
}
const asked = () => sent(KEY).map((call) => JSON.parse(call.body!).on as boolean)
const said = () => notesOf('jira', 'A1').map((note) => note.text())
/** The core takes the request that `answers` waits with, and starts `started`. */
async function take(request: ReturnType<typeof later>, started: PluginJob) {
  hub.jobs = [started]
  answerHub()
  request.give(accepted(started.id))
  await settle()
}

describe('a press', () => {
  it('shows before the core has answered', async () => {
    await start()
    answer(KEY, 'pending')
    chip().element.focus()
    await pressIt()
    expect(looks()).toEqual([false, true])
    expect(chip().find('[data-test=chip-busy]').exists()).toBe(true)
    // It can be pressed again, and has the focus still.
    expect(isOff(chip())).toBe(false)
    expect(document.activeElement).toBe(chip().element)
    expect(switchOf('jira', 'A2').attributes('aria-busy')).toBeUndefined()
    expect(asked()).toEqual([false])
  })

  it('stays when it worked, and is not busy before everything is read', async () => {
    await start()
    const request = later()
    answer(KEY, request.reply)
    await pressIt()
    await take(request, turning('turn_off'))
    expect(looks()).toEqual([false, true])

    const whole = later()
    answer(JOBS, { status: 200, body: { jobs: [], checks: [] } })
    answer(LIST, whole.reply)
    await event('plugins.changed', { done: true })
    expect(looks()).toEqual([false, false])
    whole.give({ status: 200, body: { ...hub, jobs: [], plugins: [jira('off')] } })
    await settle()
    expect(looks()).toEqual([false, false])
    // From here on the core knows best.
    await change(true, { jobs: [], plugins: [jira('on')] })
    expect(looks()).toEqual([true, false])
  })

  it('stays when a reading that began before the job ended says what was', async () => {
    await start()
    const request = later()
    answer(KEY, request.reply)
    await pressIt()
    await take(request, turning('turn_off'))

    const early = later()
    const late = later()
    answer(LIST, early.reply, late.reply)
    // Something else ended.
    await event('plugins.changed', { done: true })
    // The job ends, which the early reading knows but not what it did.
    early.give({ status: 200, body: { ...structuredClone(hub), jobs: [], plugins: [jira('on')] } })
    await settle()
    expect(looks()).toEqual([false, false])
    late.give({ status: 200, body: { ...structuredClone(hub), jobs: [], plugins: [jira('off')] } })
    await settle()
    expect(looks()).toEqual([false, false])
  })

  it('stays when that reading fails', async () => {
    await start()
    answer(KEY, accepted())
    hub.jobs = [turning('turn_off')]
    answerHub()
    await pressIt()
    answer(JOBS, { status: 200, body: { jobs: [], checks: [] } })
    answer(LIST, 'network-error')
    await event('plugins.changed', { done: true })
    expect(looks()).toEqual([false, false])
    await change(true, { jobs: [], plugins: [jira('off')] })
    expect(looks()).toEqual([false, false])
  })

  it('of a job that was over before anybody saw it', async () => {
    await start()
    answer(KEY, accepted())
    hub.plugins = [jira('off')]
    answerHub()
    await pressIt()
    expect(looks()).toEqual([false, false])
    expect(said()).toEqual([])
  })
})

describe('a press that fails', () => {
  it('as the core refused it: is taken back, says why, and tries again', async () => {
    await start()
    answer(KEY, error(500, 'INTERNAL', 'the core said'))
    await pressIt()
    expect(looks()).toEqual([true, false])
    expect(noteOf('jira', 'A1', 'plugin-failure').get('p').text()).toBe(
      "Couldn't change agent-A1: the core said",
    )
    answer(KEY, 'pending')
    await noteOf('jira', 'A1', 'plugin-try-again').trigger('click')
    await settle()
    expect(looks()).toEqual([false, true])
    expect(said()).toEqual([])
    expect(asked()).toEqual([false, false])
  })

  it.each([
    ['CANT_USE', 'cant_use', ["agent-A1 can't use this plugin's MCP server."]],
    ['OUTSIDE', 'unknown', []],
  ] as const)('as the agent is not what it was: %s', async (code, state, notes) => {
    if (state === 'unknown') hub.outside.A1 = outside(found('jira'))
    await start('off')
    answer(KEY, error(409, code, 'the core said'))
    hub.plugins = [jira(state)]
    answerHub()
    await pressIt()
    expect(said()).toEqual(notes)
    expect(asked()).toEqual([true])
  })

  it('as the job failed: is taken back, says why, and tries again', async () => {
    await start()
    answer(KEY, accepted())
    hub.jobs = [turning('turn_off')]
    answerHub()
    await pressIt()
    expect(looks()).toEqual([false, true])
    await change(true, { jobs: [turnFailed('turn_off', 'locked')] })
    expect(looks()).toEqual([true, false])
    expect(noteOf('jira', 'A1', 'plugin-failure').get('p').text()).toBe(
      "Couldn't change agent-A1: locked",
    )
    answer(KEY, accepted('J2'))
    hub.jobs = [turning('turn_off', { id: 'J2' })]
    answerHub()
    await noteOf('jira', 'A1', 'plugin-try-again').trigger('click')
    await settle()
    expect(looks()).toEqual([false, true])
    expect(said()).toEqual([])
    expect(asked()).toEqual([false, false])
  })
})

describe('pressed again while it is busy', () => {
  /** Pressed `times` before the core answers, whose job then does what it was asked. */
  async function pressed(times: number) {
    await start()
    const first = later()
    answer(KEY, first.reply)
    for (let i = 0; i < times; i++) await pressIt()
    expect(asked()).toEqual([false])
    answer(KEY, accepted('J2'))
    await take(first, turning('turn_off'))
    expect(asked()).toEqual([false])
  }

  it('back to what it was: asks for that once the first is over', async () => {
    await pressed(2)
    expect(looks()).toEqual([true, true])
    await change(true, { jobs: [turning('turn_on', { id: 'J2' })], plugins: [jira('off')] })
    expect(asked()).toEqual([false, true])
    expect(looks()).toEqual([true, true])
    await change(true, { jobs: [], plugins: [jira('on')] })
    expect(looks()).toEqual([true, false])
    expect(asked()).toEqual([false, true])
  })

  it('and once more: nothing is left to ask for', async () => {
    await pressed(3)
    expect(looks()).toEqual([false, true])
    await change(true, { jobs: [], plugins: [jira('off')] })
    expect(looks()).toEqual([false, false])
    expect(asked()).toEqual([false])
  })

  it('back to what it was, and the first failed: it is so already', async () => {
    await pressed(2)
    await change(true, { jobs: [turnFailed('turn_off', 'locked')] })
    expect(looks()).toEqual([true, false])
    expect(said()).toEqual([])
    expect(asked()).toEqual([false])
  })

  it('back to what it was, and the first failed half way: asks for it', async () => {
    await pressed(2)
    const jobs = [turnFailed('turn_off', 'locked'), turning('turn_on', { id: 'J2' })]
    await change(true, { jobs, plugins: [jira('off')] })
    expect(asked()).toEqual([false, true])
    expect(looks()).toEqual([true, true])
  })

  it('back to what it was, and the first was refused: it is so already', async () => {
    await start()
    const first = later()
    answer(KEY, first.reply)
    await pressIt()
    await pressIt()
    first.give(error(500, 'INTERNAL', 'the core said'))
    await settle()
    expect(looks()).toEqual([true, false])
    expect(said()).toEqual([])
    expect(asked()).toEqual([false])
  })

  it('and the page is closed: the last press counts all the same', async () => {
    await pressed(2)
    await dialog().get('button[aria-label=Close]').trigger('click')
    await change(true, { jobs: [turning('turn_on', { id: 'J2' })], plugins: [jira('off')] })
    expect(asked()).toEqual([false, true])
    // Nothing is left to ask for: it is not followed any more.
    const reads = sent(LIST).length
    await change(true)
    expect(sent(LIST)).toHaveLength(reads)
    await openSection('plugins')
    expect(looks()).toEqual([false, true])
    expect(isOff(chip())).toBe(true)
  })

  it('and a search or the other tab hides the row', async () => {
    await pressed(2)
    await dialog().get('[data-test=plugin-search]').setValue('nope')
    await goTo('not-installed')
    await change(true, { jobs: [turning('turn_on', { id: 'J2' })], plugins: [jira('off')] })
    expect(asked()).toEqual([false, true])
    await dialog().get('[data-test=plugin-search]').setValue('')
    expect(looks()).toEqual([true, true])
  })
})

describe('what others do', () => {
  it('another page switches it: busy, and takes no press', async () => {
    await start()
    await change(false, { jobs: [turning('turn_off')] })
    expect(looks()).toEqual([true, true])
    expect(isOff(chip())).toBe(true)
    await pressIt()
    expect(changes()).toEqual([])
  })

  it('the whole plugin is changed: takes no press', async () => {
    await start()
    const update = job({ kind: 'update', plugin: 'jira', marketplace: 'M1', step: 'updating' })
    await change(false, { jobs: [update] })
    expect(isOff(chip())).toBe(true)
    await pressIt()
    expect(changes()).toEqual([])
  })

  it('two agents are switched at once, each by itself', async () => {
    await openPlugins({ agents: [...two, agent('A3')], plugins: [jira('on')] })
    answer(KEY, 'pending')
    answer(KEY.replace('A1', 'A2'), error(500, 'INTERNAL', 'no'))
    await pressIt()
    await switchOf('jira', 'A2').trigger('click')
    await settle()
    expect(looks()).toEqual([false, true])
    expect(switchOf('jira', 'A2').attributes('aria-checked')).toBe('true')
    expect(notesOf('jira', 'A2')).not.toHaveLength(0)
  })
})
