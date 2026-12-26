// The plugins page (PRD-63): a plugin's agents in one line, and what is said under it.
import { describe, expect, it } from 'vitest'
import type { AgentPlugin } from '../src/plugins'
import { answer, settle } from './harness'
import {
  accepted,
  agent,
  answerHub,
  change,
  changes,
  chipOf,
  chipsIn,
  hub,
  inRow,
  installed,
  isOff,
  job,
  noteOf,
  notesOf,
  openPlugins,
  plugin,
  row,
  sent,
  switchesIn,
  switchOf,
  two,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const three = [...two, agent('A3')]

describe('the line of agents', () => {
  it('has one for each: on, off, and a copy of the user', async () => {
    await openPlugins({
      agents: three,
      plugins: [
        installed('jira', {
          agents: [
            { id: 'A1', state: 'on' },
            { id: 'A2', state: 'off' },
            { id: 'A3', state: 'outside_off' },
          ],
        }),
      ],
    })
    expect(chipsIn('jira')).toEqual(['agent-A1', 'agent-A2', 'agent-A3: your copy · Off'])
    const parents = ['A1', 'A2', 'A3'].map((id) => chipOf('jira', id).element.parentElement)
    expect(new Set(parents).size).toBe(1)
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
    expect(chipOf('jira', 'A3').find('button').exists()).toBe(false)
    expect(row('jira').find('[data-test=plugin-agent-notes]').exists()).toBe(false)
  })

  it('has only the copies of the user when it is not installed', async () => {
    await openPlugins({
      agents: three,
      plugins: [
        plugin('jira', {
          agents: [
            { id: 'A1', state: 'outside_on' },
            { id: 'A2', state: 'off' },
            { id: 'A3', state: 'leftover' },
          ],
        }),
        plugin('docs'),
      ],
    })
    expect(chipsIn('jira')).toEqual(['agent-A1: your copy · On'])
    expect(inRow('jira', 'plugin-agent-note')).toEqual(['agent-A3 · Installed outside the Hub'])
    expect(row('docs').find('[data-test=plugin-agents]').exists()).toBe(false)
  })
})

/** `jira`, installed, off in A1 with what a job left undone there. */
const leaving = (left: Partial<AgentPlugin>) =>
  installed('jira', {
    agents: [
      { id: 'A1', state: 'off', old: null, pending: null, ...left },
      { id: 'A2', state: 'on', old: null, pending: null },
    ],
  })
const lines = (id: string) => notesOf('jira', id).map((note) => note.text())

describe('what the Hub installs by itself', () => {
  const filling = job({ kind: 'settle', step: 'updating' })
  const waits = { pending: { ownLeft: false, error: null } }

  it('is busy, and says nothing', async () => {
    await openPlugins({ agents: two, plugins: [leaving(waits)], jobs: [filling] })
    expect(switchOf('jira', 'A1').attributes('aria-busy')).toBe('true')
    expect(isOff(switchOf('jira', 'A1'))).toBe(true)
    expect(lines('A1')).toEqual([])
    await switchOf('jira', 'A1').trigger('click')
    expect(changes()).toEqual([])
    // The other one is not waited for.
    expect(switchOf('jira', 'A2').attributes('aria-busy')).toBeUndefined()
    expect(isOff(switchOf('jira', 'A2'))).toBe(false)

    await change(true, { jobs: [], plugins: [leaving({})] })
    expect(switchOf('jira', 'A1').attributes('aria-busy')).toBeUndefined()
    expect(isOff(switchOf('jira', 'A1'))).toBe(false)
  })

  it('has Try again when that job is over', async () => {
    await openPlugins({ agents: two, plugins: [leaving(waits)] })
    expect(switchOf('jira', 'A1').attributes('aria-busy')).toBeUndefined()
    expect(lines('A1')).toEqual(['agent-A1', 'Try again'])
  })

  it('says why it failed, and tries again', async () => {
    const failed = { pending: { ownLeft: false, error: '<b>locked</b>' } }
    await openPlugins({ agents: two, plugins: [leaving(failed)], jobs: [filling] })
    expect(switchOf('jira', 'A1').attributes('aria-busy')).toBeUndefined()
    expect(lines('A1')).toEqual(["Couldn't install it in agent-A1: <b>locked</b>", 'Try again'])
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

  it.each<[string, Partial<AgentPlugin>]>([
    ['is on', { state: 'on' }],
    ['has an older one', { old: { version: null } }],
    ['has two copies', { pending: { ownLeft: true, error: 'locked' } }],
  ])('is not said of an agent that %s', async (_, over) => {
    const plugins = [leaving({ pending: { ownLeft: false, error: 'locked' }, ...over })]
    await openPlugins({ agents: two, plugins })
    expect(noteOf('jira', 'A1', 'plugin-left-why').text()).toBe('agent-A1: locked')
  })
})
