// The plugins page (PRD-55, PRD-64): moving an agent's own copy of a plugin to the Hub.
import { describe, expect, it } from 'vitest'
import type { FoundPlugin, OutsideMove, PluginJob } from '../src/plugins'
import { texts } from '../src/texts'
import { answer, calls, error, later, settle } from './harness'
import {
  accepted,
  agent,
  agentTab,
  answerHub,
  change,
  changes,
  event,
  failed,
  found,
  goTo,
  goToAgent,
  has,
  type Hub,
  hub,
  inOutside,
  inRow,
  inside,
  installed,
  isOff,
  job,
  LIST,
  move,
  openPlugins,
  outside,
  outsideKey,
  outsideRow,
  outsideRows,
  plugin,
  pressOutside,
  row,
  sent,
  states,
  switchesIn,
  two,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const MOVE = 'POST /api/plugins/move'
/** `jira` in an agent, which can be moved. */
const mine = (over: Partial<OutsideMove> = {}, own: Partial<FoundPlugin> = {}) =>
  found('jira', { version: '1.12.1', move: move('jira', over), ...own })
const stuck = found('jira', { version: '1.12.1', blocked: 'other_hub' })
const moving = (over: Partial<PluginJob> = {}) =>
  job({ kind: 'move', plugin: 'jira', marketplace: 'M1', step: 'moving', ...over })
const button = () => outsideRow('jira').get<HTMLElement>('[data-test=plugin-move]')
const confirm = () => outsideRow('jira').find('[data-test=plugin-move-confirm]')
/** What the confirmation says. */
const said = (what: 'agent' | 'note') => inOutside('jira', `plugin-move-${what}`)
const bodies = () => sent(MOVE).map((c) => JSON.parse(c.body!))
const focused = () => document.activeElement?.getAttribute('data-test')

/** The last tab, at `jira` of A1. */
async function start(over: Partial<Hub> = {}) {
  await openPlugins({ agents: two, plugins: [plugin('jira')], outside: { A1: outside(mine()) }, ...over })
  await goTo('outside')
}

describe('asks before it moves', () => {
  it.each<[string, Partial<OutsideMove>, string | null, string]>([
    ['another version', {}, '1.12.1', 'agent-A1: 1.12.1 → 1.13.0'],
    ['the same version', { alsoHub: true }, '1.13.0', 'agent-A1: 1.13.0'],
    ['the agent does not say which', {}, null, 'agent-A1: 1.13.0'],
    ['nobody knows the new one', { version: null }, '1.12.1', 'agent-A1: 1.12.1'],
    ['nobody knows either', { version: null }, null, 'agent-A1'],
  ])('says what will be: %s', async (_, over, version, outcome) => {
    await start({ outside: { A1: outside(mine(over, { version })) } })
    await pressOutside('jira', 'plugin-move')
    expect(confirm().get('[data-test=plugin-move-title]').text()).toBe('Move "jira" to the Hub?')
    expect(said('agent')).toEqual([outcome])
    expect(said('note')).toEqual([])
    expect(confirm().get('[data-test=plugin-move-text]').text()).toBe(
      'The Hub installs its own copy, then removes yours. Settings a project has for your copy stop working.',
    )
  })

  it.each<[string, Partial<OutsideMove>, string]>([
    [
      'saved data',
      { savedData: true },
      "Data your copy saved stays on disk, but the Hub's copy starts without it.",
    ],
    [
      'an unknown source',
      { unknownSource: true },
      "agent-A1 doesn't say where its copy came from. The Hub uses the one from market-M1.",
    ],
    ['another copy', { stays: 'team-tools' }, 'Your copy from team-tools stays.'],
    [
      'nobody has looked into it',
      { unchecked: true },
      "Not checked yet. The Hub downloads and checks it first, and moves nothing if it can't be installed.",
    ],
  ])('says what is special: %s', async (_, over, note) => {
    await start({ outside: { A1: outside(mine(over)) } })
    await pressOutside('jira', 'plugin-move')
    expect(said('note')).toEqual([note])
  })

  it.each<[string, string[], string | null, string[]]>([
    ['two', ['A2', 'A3'], '1.13.0', ['agent-A2: installs 1.13.0, on', 'agent-A3: installs 1.13.0, on']],
    ['one, and nobody knows the version', ['A3'], null, ['agent-A3: installs it, on']],
    ['none', [], '1.13.0', []],
    // The core did not ask it.
    ['not one that has its own', ['A2', 'A4'], '1.13.0', ['agent-A2: installs 1.13.0, on']],
  ])('says which other agents get it too: %s', async (_, others, version, lines) => {
    await start({
      agents: [...two, agent('A3'), agent('A4')],
      outside: { A1: outside(mine({ version, others })), A4: outside(stuck) },
    })
    await pressOutside('jira', 'plugin-move')
    expect(said('agent').slice(1)).toEqual(lines)
    answer(MOVE, 'pending')
    await pressOutside('jira', 'plugin-confirm-move')
    expect(bodies()).toEqual([{ marketplace: 'M1', plugin: 'jira', agents: ['A1'] }])
  })

  it('and sends nothing until Move is pressed', async () => {
    await start()
    button().element.focus()
    await pressOutside('jira', 'plugin-move')
    expect(focused()).toBe('plugin-cancel-move')
    await pressOutside('jira', 'plugin-cancel-move')
    expect(confirm().exists()).toBe(false)
    expect(changes()).toEqual([])
    expect(focused()).toBe('plugin-move')

    answer(MOVE, 'pending')
    await pressOutside('jira', 'plugin-move')
    await pressOutside('jira', 'plugin-confirm-move')
    expect(bodies()).toHaveLength(1)
    expect(confirm().exists()).toBe(false)
    expect(button().text()).toBe('Waiting…')
    expect(focused()).toBe('plugin-move')
  })

  it('waits for a change of the plugin that goes on', async () => {
    await start()
    await pressOutside('jira', 'plugin-move')
    await change(false, { jobs: [job({ plugin: 'jira', marketplace: 'M1' })] })
    const yes = () => outsideRow('jira').get('[data-test=plugin-confirm-move]')
    expect(isOff(yes())).toBe(true)
    await yes().trigger('click')
    await settle()
    expect(confirm().exists()).toBe(true)
    expect(changes()).toEqual([])

    await change(true, { jobs: [] })
    expect(isOff(yes())).toBe(false)
    answer(MOVE, 'pending')
    await yes().trigger('click')
    await settle()
    expect(changes()).toHaveLength(1)
  })

  it('what changed meanwhile', async () => {
    await start()
    await pressOutside('jira', 'plugin-move')
    const again = async (own: FoundPlugin) => {
      hub.outside = { A1: outside(own) }
      answerHub()
      await change(false, { jobs: [job({ kind: 'settle', plugin: 'docs', marketplace: 'M1' })] })
      await change(true, { jobs: [] })
    }
    await again(mine({}, { version: '1.12.2' }))
    expect(said('agent')).toEqual(['agent-A1: 1.12.2 → 1.13.0'])
    expect(focused()).toBe('plugin-cancel-move')
    await again(stuck)
    expect(confirm().exists()).toBe(false)
    expect(document.activeElement).toBe(outsideRow('jira').element)
    // It does not open by itself when it can be moved again.
    await again(mine())
    expect(confirm().exists()).toBe(false)
    expect(changes()).toEqual([])
  })
})

describe('moves a plugin', () => {
  it('and says so until the agent has said what it has now', async () => {
    await start({ outside: { A1: outside(mine(), found('docs')) } })
    const asked = later()
    answer(MOVE, asked.reply)
    await pressOutside('jira', 'plugin-move')
    await pressOutside('jira', 'plugin-confirm-move')
    hub.jobs = [moving({ step: 'downloading' })]
    answerHub()
    asked.give(accepted())
    await settle()
    expect(button().text()).toBe('Downloading…')
    await change(false, { jobs: [moving()] })
    expect(button().text()).toBe('Moving…')
    expect(isOff(button())).toBe(true)
    await pressOutside('jira', 'plugin-move')
    expect(confirm().exists()).toBe(false)

    const slow = later()
    Object.assign(hub, { jobs: [], plugins: [installed('jira', { agents: states('on', 'on') })] })
    answerHub()
    answer(outsideKey('A1'), slow.reply)
    await event('plugins.changed', { done: true })
    // The Hub has it already.
    expect(switchesIn('jira')).toHaveLength(2)
    expect(button().text()).toBe('Moving…')
    expect(isOff(button())).toBe(true)
    slow.give({ status: 200, body: outside(found('docs')) })
    await settle()
    expect(outsideRows()).toHaveLength(1)
    expect(document.activeElement).toBe(agentTab('A1').element)
    expect(has('plugin-failure')).toBe(false)
  })

  it('in the agent it was asked for, while the other one waits', async () => {
    await start({ agents: [...two, agent('A3')], outside: { A1: outside(mine()), A2: outside(mine()) } })
    answer(MOVE, accepted())
    hub.jobs = [moving()]
    answerHub()
    await pressOutside('jira', 'plugin-move')
    await pressOutside('jira', 'plugin-confirm-move')
    expect(button().text()).toBe('Moving…')
    await goToAgent('A2')
    expect(button().text()).toBe('Move to Hub')
    expect(isOff(button())).toBe(true)
    await goToAgent('A1')
    expect(button().text()).toBe('Moving…')
    // The row of the Hub's, too, takes no other change meanwhile.
    expect(isOff(row('jira').get('[data-test=plugin-install]'))).toBe(true)
  })

  it('as another page asked for it: it does not say in which agent', async () => {
    await start({ outside: { A1: outside(mine()), A2: outside(mine()) }, jobs: [moving()] })
    expect(button().text()).toBe('Moving…')
    await goToAgent('A2')
    expect(button().text()).toBe('Moving…')
  })
})

describe('a move that fails', () => {
  const failedMove = (code: string, message: string, over: Partial<PluginJob> = {}) =>
    failed(code, message, { kind: 'move', plugin: 'jira', marketplace: 'M1', ...over })
  const text = () => outsideRow('jira').get('[data-test=plugin-failure] p').text()
  async function moveIt() {
    await pressOutside('jira', 'plugin-move')
    answer(MOVE, accepted())
    hub.jobs = [moving()]
    answerHub()
    await pressOutside('jira', 'plugin-confirm-move')
  }

  it('in the agent: says why in its row, and tries again', async () => {
    const failures = [{ agent: 'A1', message: '<b>locked</b>' }]
    await start({
      outside: { A1: outside(mine()), A2: outside(mine()) },
      jobs: [failedMove('AGENTS_FAILED', '', { failures })],
    })
    expect(text()).toBe("Couldn't move it in agent-A1: <b>locked</b>")
    expect(inRow('jira', 'plugin-failure')).toEqual([])
    await goToAgent('A2')
    expect(outsideRow('jira').find('[data-test=plugin-failure]').exists()).toBe(false)
    await goToAgent('A1')
    answer(MOVE, accepted('J2'))
    hub.jobs = [moving({ id: 'J2' })]
    answerHub()
    await pressOutside('jira', 'plugin-try-again')
    expect(confirm().exists()).toBe(false)
    expect(bodies().map((body) => body.agents)).toEqual([['A1']])
  })

  it('in the agent: no Try again where it cannot be moved any more', async () => {
    const failures = [{ agent: 'A1', message: 'locked' }]
    await start({
      outside: { A1: outside(stuck) },
      jobs: [failedMove('AGENTS_FAILED', '', { failures })],
    })
    expect(text()).toBe("Couldn't move it in agent-A1: locked")
    expect(has('plugin-try-again')).toBe(false)
  })

  it('in another agent, which only gets it: said in the row of the Hub', async () => {
    const failures = [{ agent: 'A2', message: 'locked' }]
    await start({
      plugins: [installed('jira', { agents: states('on', 'unknown') })],
      outside: {},
      jobs: [failedMove('AGENTS_FAILED', '', { failures })],
    })
    expect(inRow('jira', 'plugin-failure')).toEqual(["Couldn't move it in agent-A2: lockedTry again"])
    const TURN = 'PUT /api/plugins/installed/jira/agents/A2'
    answer(TURN, 'pending')
    await inside('jira', 'plugin-try-again')
    expect(sent(TURN).map((c) => c.body)).toEqual(['{"on":true}'])
  })

  it('in another agent: once, where something is left to be done there', async () => {
    await start({
      plugins: [
        installed('jira', {
          agents: [
            { id: 'A1', state: 'on', pending: null },
            { id: 'A2', state: 'off', pending: { error: 'locked' } },
          ],
        }),
      ],
      outside: {},
      jobs: [failedMove('AGENTS_FAILED', '', { failures: [{ agent: 'A2', message: 'locked' }] })],
    })
    expect(has('plugin-failure')).toBe(false)
    expect(inRow('jira', 'plugin-left-why')).toEqual(['agent-A2: locked'])
  })

  it('before any agent: tries the one asked for again', async () => {
    await start()
    await moveIt()
    await change(true, { jobs: [failedMove('DOWNLOAD_FAILED', 'fatal: no')] })
    expect(text()).toBe(texts.pluginDownloadFailed('this computer'))
    expect(inOutside('jira', 'plugin-failure-detail')).toEqual(['fatal: no'])
    expect(inRow('jira', 'plugin-failure')).toEqual([])
    await pressOutside('jira', 'plugin-try-again')
    expect(confirm().exists()).toBe(false)
    expect(bodies().map((body) => body.agents)).toEqual([['A1'], ['A1']])
  })

  it('before any agent, asked for elsewhere: asks first', async () => {
    await start({ jobs: [failedMove('DOWNLOAD_FAILED', 'fatal: no')] })
    await pressOutside('jira', 'plugin-try-again')
    expect(confirm().exists()).toBe(true)
    expect(changes()).toEqual([])
  })

  it('as there is nothing to move: asks the agent again', async () => {
    await start()
    await pressOutside('jira', 'plugin-move')
    answer(MOVE, error(409, 'NOTHING_TO_MOVE', 'core'))
    hub.outside = {}
    answerHub()
    calls.length = 0
    await pressOutside('jira', 'plugin-confirm-move')
    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([MOVE, LIST, outsideKey('A1')])
    expect(outsideRows()).toHaveLength(0)
    expect(has('plugin-failure')).toBe(false)
    expect(document.activeElement).toBe(agentTab('A1').element)
  })

  it('as the core refused it: says why, also after another agent was shown, and tries again', async () => {
    await start()
    await pressOutside('jira', 'plugin-move')
    answer(MOVE, error(500, 'INTERNAL', 'the core said'))
    await pressOutside('jira', 'plugin-confirm-move')
    expect(text()).toBe('the core said')
    await goToAgent('A2')
    await goToAgent('A1')
    expect(text()).toBe('the core said')
    await pressOutside('jira', 'plugin-try-again')
    expect(bodies().map((body) => body.agents)).toEqual([['A1'], ['A1']])
  })
})
