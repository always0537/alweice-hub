// The plugins page (PRD-63, PRD-64): a plugin's agents, one small switch for each, and what is said
// of them behind the "i" and under the row.
import { describe, expect, it } from 'vitest'
import type { AgentPlugin } from '../src/plugins'
import { answer, settle } from './harness'
import {
  accepted,
  agent,
  answerHub,
  chipOf,
  chipsIn,
  changes,
  failed,
  found,
  hub,
  inRow,
  inside,
  installed,
  isOff,
  job,
  noteOf,
  notesOf,
  openPlugins,
  outside,
  plugin,
  row,
  sent,
  states,
  switchesIn,
  switchOf,
  two,
  unread,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const TURN = 'PUT /api/plugins/installed/jira/agents/A1'
const chip = (id: string) => chipOf('jira', id).get<HTMLButtonElement>('button')
const mark = (id: string) =>
  chip(id)
    .findAll('[data-test]')
    .map((one) => one.attributes('data-test'))

describe('the switches', () => {
  it('has one for each agent of an installed plugin', async () => {
    await openPlugins({
      agents: two,
      plugins: [installed('jira', { agents: states('on', 'off') }), plugin('docs')],
    })
    expect(chipsIn('jira')).toEqual(['agent-A1', 'agent-A2'])
    expect(row('jira').get('[data-test=plugin-agents]').attributes('aria-label')).toBe(
      'jira in your agents',
    )
    expect(
      switchesIn('jira').map((one) => [
        one.element.tagName,
        one.attributes('aria-label'),
        one.attributes('aria-checked'),
        one.find('[data-test=chip-check]').exists(),
        one.classes('font-semibold'),
      ]),
    ).toEqual([
      ['BUTTON', 'agent-A1', 'true', true, true],
      ['BUTTON', 'agent-A2', 'false', false, false],
    ])
    expect(row('jira').find('[data-test=plugin-agent-notes]').exists()).toBe(false)
    expect(inRow('jira', 'plugin-agent-hint')).toEqual([])
    expect(row('docs').find('[data-test=plugin-agents]').exists()).toBe(false)
  })

  it('say what the Hub has set, whatever the agents do', async () => {
    const agents = [...two, agent('A3'), agent('A4', { available: false, reason: 'CLI not found.' })]
    await openPlugins({
      agents,
      plugins: [installed('jira', { agents: states('cant_use', 'unknown', 'unknown', 'unavailable') })],
      outside: { A2: unread('It timed out.') },
    })
    const said = {
      A1: "agent-A1 can't use this plugin's MCP server.",
      A2: "agent-A2 isn't available: It timed out.",
      A3: "The Hub doesn't know this yet for agent-A3.",
      A4: "agent-A4 isn't available: CLI not found.",
    }
    for (const [id, why] of Object.entries(said)) {
      expect(chip(id).attributes('aria-label')).toBe(`agent-${id}: ${why}`)
      expect(isOff(chip(id))).toBe(true)
      await chip(id).trigger('click')
    }
    expect(inRow('jira', 'plugin-agent-hint')).toEqual(Object.values(said))
    expect(mark('A1')).toEqual(['chip-empty'])
    // Neither on nor off: nobody knows.
    for (const id of ['A2', 'A3', 'A4']) {
      expect(mark(id)).toEqual(['chip-unknown'])
      expect(chip(id).attributes('role')).toBeUndefined()
      expect(chip(id).attributes('aria-checked')).toBeUndefined()
    }
    expect(changes()).toEqual([])
  })

  it('of an agent with a copy of its own leads to that', async () => {
    await openPlugins({
      agents: two,
      plugins: [installed('jira', { agents: states('on', 'unknown') })],
      outside: { A2: outside(found('JIRA')) },
    })
    expect(mark('A2')).toEqual(['chip-unknown'])
    expect(chip('A2').attributes('aria-label')).toBe('agent-A2: agent-A2 has its own copy')
    expect(inRow('jira', 'plugin-own-copy')).toEqual(['agent-A2 has its own copy'])
  })
})

/** `jira`, installed, off in A1 with what a job left undone there. */
const leaving = (left: Partial<AgentPlugin>) =>
  installed('jira', {
    agents: [
      { id: 'A1', state: 'off', pending: null, ...left },
      { id: 'A2', state: 'on', pending: null },
    ],
  })
const lines = (id: string) =>
  row('jira')
    .findAll(`[data-test=plugin-agent-notes][data-id=${id}] [data-test]`)
    .map((note) => note.text())

describe('what the Hub installs by itself', () => {
  const filling = job({ kind: 'settle', step: 'updating' })

  it('is off meanwhile, and can be turned on', async () => {
    // The core says nothing is pending where a job is about to do it.
    await openPlugins({ agents: two, plugins: [leaving({})], jobs: [filling] })
    expect(switchOf('jira', 'A1').attributes('aria-checked')).toBe('false')
    expect(switchOf('jira', 'A1').attributes('aria-busy')).toBeUndefined()
    expect(isOff(switchOf('jira', 'A1'))).toBe(false)
    expect(lines('A1')).toEqual([])
    answer(TURN, 'pending')
    await switchOf('jira', 'A1').trigger('click')
    await settle()
    expect(sent(TURN).map((call) => call.body)).toEqual(['{"on":true}'])
  })

  it('has Try again where it was not tried and no job is about to', async () => {
    await openPlugins({ agents: two, plugins: [leaving({ pending: { error: null } })] })
    expect(lines('A1')).toEqual(['agent-A1', 'Try again'])
    expect(notesOf('jira', 'A2')).toEqual([])
  })

  it.each([
    ['unknown', "Couldn't install it in agent-A1: <b>locked</b>"],
    // It can be there, as when an update of it failed.
    ['off', 'agent-A1: <b>locked</b>'],
  ] as const)('says why it failed, and tries again: %s', async (state, why) => {
    const left = { state, pending: { error: '<b>locked</b>' } }
    await openPlugins({ agents: two, plugins: [leaving(left)], jobs: [filling] })
    expect(chip('A1').attributes('aria-busy')).toBeUndefined()
    expect(lines('A1')).toEqual([why, 'Try again'])
    const SETTLE = 'POST /api/plugins/installed/jira/agents/A1/settle'
    answer(SETTLE, accepted('J2'))
    hub.jobs = [
      job({ id: 'J2', kind: 'settle', plugin: 'jira', marketplace: 'M1', agent: 'A1', step: 'updating' }),
    ]
    answerHub()
    await noteOf('jira', 'A1', 'plugin-settle').trigger('click')
    await settle()
    expect(sent(SETTLE)).toHaveLength(1)
    expect(lines('A1')).toEqual(['agent-A1', 'Updating…'])
  })

  it.each(['on', 'off', 'cant_use'] as const)('does not say that it is not there: %s', async (state) => {
    await openPlugins({ agents: two, plugins: [leaving({ state, pending: { error: 'locked' } })] })
    expect(noteOf('jira', 'A1', 'plugin-left-why').text()).toBe('agent-A1: locked')
  })
})

describe('turning it on where installing it failed', () => {
  const jobs = [
    failed('AGENTS_FAILED', '', {
      plugin: 'jira',
      marketplace: 'M1',
      failures: [{ agent: 'A1', message: 'locked' }],
    }),
  ]
  const start = () =>
    openPlugins({
      agents: two,
      plugins: [installed('jira', { agents: states('unknown', 'on') })],
      jobs,
    })

  it('works where nothing is known, and shows at once', async () => {
    await start()
    expect(inRow('jira', 'plugin-failure')).toEqual(["Couldn't change agent-A1: lockedTry again"])
    answer(TURN, 'pending')
    await inside('jira', 'plugin-try-again')
    expect(sent(TURN).map((call) => call.body)).toEqual(['{"on":true}'])
    expect(chip('A1').attributes('aria-checked')).toBe('true')
    expect(chip('A1').attributes('aria-busy')).toBe('true')
  })

  it('says why when that fails too, and tries again', async () => {
    await start()
    answer(TURN, accepted('J2'))
    const turning = { kind: 'turn_on', plugin: 'jira', marketplace: 'M1', agent: 'A1' } as const
    hub.jobs = [failed('AGENTS_FAILED', '', { ...turning, id: 'J2', failures: [{ agent: 'A1', message: 'still locked' }] })]
    answerHub()
    await inside('jira', 'plugin-try-again')
    expect(mark('A1')).toEqual(['chip-unknown'])
    expect(noteOf('jira', 'A1', 'plugin-failure').get('p').text()).toBe(
      "Couldn't change agent-A1: still locked",
    )
    answer(TURN, 'pending')
    await noteOf('jira', 'A1', 'plugin-try-again').trigger('click')
    await settle()
    expect(sent(TURN).map((call) => call.body)).toEqual(['{"on":true}', '{"on":true}'])
  })
})
