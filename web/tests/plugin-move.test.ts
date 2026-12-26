// The plugins dialog (PRD-55): moving the user's own copies of plugins to the Hub.
import { describe, expect, it } from 'vitest'
import type { OutsidePlugin, OwnCopy, Plugin, PluginJob, PluginMove } from '../src/plugins'
import { texts } from '../src/texts'
import { answer, calls, error, later, settle } from './harness'
import {
  accepted,
  agent,
  answerHub,
  canInstall,
  change,
  changes,
  chipsIn,
  dialog,
  failed,
  has,
  hub,
  inRow,
  inside,
  installed,
  isOff,
  job,
  listed,
  machine,
  market,
  openPlugins,
  openWith,
  pick,
  plugin,
  remote,
  row,
  rowNames,
  sent,
  states,
  switchesIn,
  two,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const MOVE = 'POST /api/plugins/move'
const own = (id: string, over: Partial<OwnCopy> = {}): OwnCopy => ({
  id,
  version: '1.12.1',
  blocked: null,
  from: 'market-M1',
  unknownSource: false,
  savedData: false,
  alsoHub: false,
  stays: null,
  ...over,
})
const toMove = (agents: OwnCopy[], over: Partial<PluginMove> = {}): PluginMove => ({
  version: '1.13.0',
  unchecked: false,
  agents,
  ...over,
})
/** `jira`, which A1 and A2 have their own copy of. */
const theirs = (move: PluginMove, over: Partial<Plugin> = {}) =>
  plugin('jira', { version: '1.13.0', agents: states('outside_on', 'outside_off'), move, ...over })
const moving = (over: Partial<PluginJob> = {}) =>
  job({ kind: 'move', plugin: 'jira', marketplace: 'M1', step: 'moving', ...over })
const button = (name = 'jira') => row(name).find<HTMLElement>('[data-test=plugin-move]')
const confirm = () => row('jira').find('[data-test=plugin-move-confirm]')
/** What the confirmation says of each agent, line by line. */
const outcomes = () =>
  confirm()
    .findAll('[data-test=plugin-move-agent]')
    .map((one) => one.findAll('p').map((line) => line.text()))
const bodies = () => sent(MOVE).map((c) => JSON.parse(c.body!))
const focused = () => document.activeElement?.getAttribute('data-test')

describe('offers to move a plugin', () => {
  it('where an agent has a copy that can be moved', async () => {
    await openPlugins({
      agents: two,
      plugins: [
        theirs(toMove([own('A1', { blocked: 'other_hub' }), own('A2')])),
        installed('docs', {
          agents: states('on', 'on'),
          move: toMove([own('A1', { alsoHub: true }), own('A2', { alsoHub: true })]),
        }),
        plugin('plain', { move: null }),
      ],
    })
    expect(inRow('jira', 'plugin-move')).toEqual(['Move to Hub'])
    expect(inRow('jira', 'plugin-not-moved')).toEqual([])
    expect(chipsIn('jira')).toEqual(['agent-A1: your copy · On', 'agent-A2: your copy · Off'])
    expect(inRow('docs', 'plugin-move')).toEqual(['Move to Hub'])
    expect(inRow('plain', 'plugin-move')).toEqual([])
    expect(inRow('plain', 'plugin-not-moved')).toEqual([])
  })

  it.each<[string, string[] | undefined, string[]]>([
    ['no other agent gets it', [], []],
    ['another agent gets it too', ['A2'], []],
    ['an older Hub does not say', undefined, ['Install']],
  ])('and Install only on an older Hub: %s', async (_, others, install) => {
    await openPlugins({
      agents: two,
      plugins: [theirs(toMove([own('A1')], { others }), { agents: states('outside_on', 'off') })],
    })
    expect(inRow('jira', 'plugin-move')).toEqual(['Move to Hub'])
    expect(inRow('jira', 'plugin-install')).toEqual(install)
  })

  it('and Install where no copy can be moved', async () => {
    const elsewhere = own('A1', { blocked: 'other_source', from: 'team-tools' })
    await openPlugins({
      agents: two,
      plugins: [
        theirs(toMove([elsewhere], { others: ['A2'] }), { agents: states('outside_on', 'off') }),
      ],
    })
    expect(button().exists()).toBe(false)
    expect(canInstall('jira')).toBe(true)
    expect(inRow('jira', 'plugin-not-moved')).toEqual(["Can't move: add team-tools first."])
  })

  it('and says that it is being installed, as another page asked', async () => {
    await openPlugins({
      agents: two,
      plugins: [
        theirs(toMove([own('A1')], { others: ['A2'] }), { agents: states('outside_on', 'off') }),
      ],
      jobs: [job({ plugin: 'jira', marketplace: 'M1', step: 'installing' })],
    })
    expect(inRow('jira', 'plugin-install')).toEqual([])
    expect(inRow('jira', 'plugin-doing')).toEqual(['Installing…'])
    expect(button().attributes('aria-disabled')).toBe('true')
  })

  it.each([false, true])('or says why not: installed %s', async (isInstalled) => {
    const agents = [agent('A1'), agent('A2'), agent('A3'), agent('A4')]
    const blocked = toMove([
      own('A1', { blocked: 'other_source', from: 'team-tools' }),
      own('A2', { blocked: 'other_source', from: 'market-M2' }),
      own('A3', { blocked: 'other_hub' }),
      own('A4', { blocked: 'cant_use' }),
    ])
    await openPlugins({
      agents,
      marketplaces: [market('M1'), market('M2')],
      plugins: [
        plugin('jira', {
          installed: isInstalled,
          agents: agents.map(({ id }) => ({ id, state: 'outside_on' })),
          move: blocked,
        }),
      ],
    })
    expect(button().exists()).toBe(false)
    expect(inRow('jira', 'plugin-not-moved')).toEqual([
      "Can't move: add team-tools first.",
      "Can't move: it was installed from market-M2.",
      "Can't move: it was installed by another Alweice Hub.",
      "Can't move: agent-A4 can't use its MCP server.",
    ])
  })

  it('or says why not: once when it is the same in every agent', async () => {
    const elsewhere = { blocked: 'other_source', from: 'team-tools' } as const
    await openPlugins({
      agents: two,
      plugins: [theirs(toMove([own('A1', elsewhere), own('A2', elsewhere)]))],
    })
    expect(inRow('jira', 'plugin-not-moved')).toEqual(["Can't move: add team-tools first."])
    expect(inRow('jira', 'plugin-why')).toEqual([])
  })

  it.each<[string, Partial<Plugin>, string]>([
    ['it has more', { install: 'extras', extras: ['agents'] }, 'it also has agents.'],
    ['it needs settings', { install: 'settings' }, 'it needs settings.'],
    ['its name is taken', { install: 'same_name' }, 'another plugin named "jira" is installed.'],
  ])('or says why not: as it cannot be installed: %s', async (_, over, why) => {
    await openPlugins({
      agents: two,
      plugins: [
        plugin('jira', { agents: states('outside_on', 'off'), move: null, ...over }),
        plugin('docs', { move: null, ...over }),
      ],
    })
    expect(inRow('jira', 'plugin-not-moved')).toEqual([`Can't move: ${why}`])
    expect(inRow('jira', 'plugin-why')).toEqual([])
    expect(button().exists()).toBe(false)
    // Without a copy of the user's own it is as it was.
    expect(inRow('docs', 'plugin-not-moved')).toEqual([])
    expect(inRow('docs', 'plugin-why')).toHaveLength(1)
  })

  it('and says so once where the agent cannot use the plugin', async () => {
    await openPlugins({
      plugins: [
        installed('jira', {
          agents: [{ id: 'A1', state: 'cant_use' }],
          move: toMove([own('A1', { blocked: 'cant_use', alsoHub: true })]),
        }),
      ],
    })
    expect(row('jira').text().split("can't use")).toHaveLength(2)
  })

  it('says that it is being moved', async () => {
    const plugins = [theirs(toMove([own('A1')]))]
    await openPlugins({ agents: two, plugins, jobs: [moving({ step: 'downloading' })] })
    expect(button().text()).toBe('Downloading…')
    await change(false, { jobs: [moving()] })
    expect(button().text()).toBe('Moving…')
    expect(button().attributes('aria-disabled')).toBe('true')
    await inside('jira', 'plugin-move')
    expect(confirm().exists()).toBe(false)
    expect(inRow('jira', 'plugin-doing')).toEqual([])
    // Read again while the job goes on.
    await change(true, { plugins: [installed('jira', { agents: states('on', 'off') })] })
    expect(inRow('jira', 'plugin-moving')).toEqual(['Moving…'])
    expect(row('jira').get('[data-test=plugin-remove]').text()).toBe('Remove')
    for (const one of switchesIn('jira')) expect(isOff(one)).toBe(true)
  })
})

describe('asks before it moves', () => {
  it('says what will be', async () => {
    await openPlugins({
      agents: [...two, agent('A3'), agent('A4'), agent('A5')],
      plugins: [
        theirs(
          toMove([
            own('A1'),
            own('A2', { alsoHub: true, version: '1.13.0' }),
            own('A3', { version: null }),
            own('A4', { blocked: 'other_source', from: 'team-tools' }),
          ]),
        ),
      ],
    })
    await inside('jira', 'plugin-move')
    expect(confirm().get('[data-test=plugin-move-title]').text()).toBe('Move "jira" to the Hub?')
    expect(outcomes()).toEqual([
      ['agent-A1: 1.12.1 → 1.13.0'],
      ['agent-A2: 1.13.0'],
      ['agent-A3: 1.13.0'],
      [
        'agent-A4: stays as it is. Installed from team-tools. Add that marketplace here to move it.',
      ],
    ])
    expect(confirm().get('[data-test=plugin-move-text]').text()).toBe(
      'The Hub installs its own copy, then removes yours. Settings a project has for your copy stop working. Copies installed for one project only are not moved.',
    )
    expect(confirm().find('[data-test=plugin-move-unchecked]').exists()).toBe(false)
  })

  it('says what is special', async () => {
    await openPlugins({
      agents: two,
      plugins: [
        theirs(
          toMove(
            [
              own('A1', { savedData: true, stays: 'team-tools' }),
              own('A2', { version: null, unknownSource: true, from: null }),
            ],
            { version: null, unchecked: true },
          ),
          { install: 'unchecked', version: null },
        ),
      ],
    })
    await inside('jira', 'plugin-move')
    expect(outcomes()).toEqual([
      [
        'agent-A1: 1.12.1',
        "Data your copy saved stays on disk, but the Hub's copy starts without it.",
        'Your copy from team-tools stays.',
      ],
      ['agent-A2', "agent-A2 doesn't say where its copy came from."],
    ])
    expect(confirm().get('[data-test=plugin-move-unchecked]').text()).toBe(
      "Not checked yet. The Hub downloads and checks it first, and moves nothing if it can't be installed.",
    )
  })

  it.each<[string, string[] | undefined, string | null, string[][]]>([
    ['two', ['A2', 'A3'], '1.13.0', [['agent-A2: installs 1.13.0, on'], ['agent-A3: installs 1.13.0, on']]],
    ['one, and nobody knows the version', ['A3'], null, [['agent-A3: installs it, on']]],
    ['none', [], '1.13.0', []],
    ['an older Hub does not say', undefined, '1.13.0', []],
  ])('says which other agents get it too: %s', async (_, others, version, said) => {
    await openPlugins({
      agents: [...two, agent('A3')],
      plugins: [theirs(toMove([own('A1')], { version, others }))],
    })
    await inside('jira', 'plugin-move')
    expect(outcomes().slice(1)).toEqual(said)
    answer(MOVE, 'pending')
    await inside('jira', 'plugin-confirm-move')
    expect(bodies()).toEqual([{ marketplace: 'M1', plugin: 'jira', agents: ['A1'] }])
  })

  it('and sends nothing until Move is pressed', async () => {
    await openPlugins({
      agents: two,
      plugins: [theirs(toMove([own('A1'), own('A2', { blocked: 'other_hub' })]))],
    })
    button().element.focus()
    await inside('jira', 'plugin-move')
    expect(focused()).toBe('plugin-cancel-move')
    await inside('jira', 'plugin-cancel-move')
    expect(confirm().exists()).toBe(false)
    expect(changes()).toEqual([])
    expect(focused()).toBe('plugin-move')

    answer(MOVE, 'pending')
    await inside('jira', 'plugin-move')
    await inside('jira', 'plugin-confirm-move')
    expect(bodies()).toEqual([{ marketplace: 'M1', plugin: 'jira', agents: ['A1'] }])
    expect(confirm().exists()).toBe(false)
    expect(button().text()).toBe('Waiting…')
    expect(focused()).toBe('plugin-move')
  })

  it('one thing at a time', async () => {
    await openPlugins({
      agents: two,
      plugins: [installed('jira', { agents: states('on', 'on'), move: toMove([own('A1')]) })],
    })
    await inside('jira', 'plugin-remove')
    await inside('jira', 'plugin-move')
    expect(confirm().exists()).toBe(true)
    expect(inRow('jira', 'plugin-remove-text')).toEqual([])
    await inside('jira', 'plugin-remove')
    expect(confirm().exists()).toBe(false)
    expect(inRow('jira', 'plugin-remove-text')).toHaveLength(1)
    expect(changes()).toEqual([])
  })
})

it.each(['move', 'remove'])('what is confirmed waits for a change that goes on: %s', async (what) => {
  const plugins = [installed('jira', { agents: states('on', 'on'), move: toMove([own('A1')]) })]
  await openPlugins({ agents: two, plugins })
  await inside('jira', `plugin-${what}`)
  await change(false, { jobs: [job({ kind: 'update', plugin: 'jira', marketplace: 'M1' })] })
  const yes = () => row('jira').get(`[data-test=plugin-confirm-${what}]`)
  expect(yes().attributes('aria-disabled')).toBe('true')
  await yes().trigger('click')
  await settle()
  expect(row('jira').find(`[data-test=plugin-confirm-${what}]`).exists()).toBe(true)
  expect(changes()).toEqual([])

  await change(true, { jobs: [] })
  expect(yes().attributes('aria-disabled')).toBeUndefined()
  answer(MOVE, 'pending')
  answer('DELETE /api/plugins/installed/jira', 'pending')
  await yes().trigger('click')
  await settle()
  expect(changes()).toHaveLength(1)
  expect(row('jira').find(`[data-test=plugin-confirm-${what}]`).exists()).toBe(false)
})

describe('moves a plugin', () => {
  it('and stays in its place', async () => {
    const others = [installed('docs'), plugin('chat')]
    const mine = theirs(toMove([own('A1'), own('A2')]))
    await openPlugins({ agents: two, plugins: [others[0]!, mine, others[1]!] })
    const asked = later()
    answer(MOVE, asked.reply)
    await inside('jira', 'plugin-move')
    await inside('jira', 'plugin-confirm-move')
    hub.jobs = [moving()]
    answerHub()
    asked.give(accepted())
    await settle()
    expect(button().text()).toBe('Moving…')
    expect(focused()).toBe('plugin-move')

    await change(true, {
      jobs: [],
      plugins: [others[0]!, installed('jira', { agents: states('on', 'off'), move: null }), others[1]!],
    })
    expect(button().exists()).toBe(false)
    expect(document.activeElement).toBe(row('jira').element)
    expect(rowNames()).toEqual(['docs', 'jira', 'chat'])
    expect(switchesIn('jira').map((s) => s.attributes('aria-checked'))).toEqual(['true', 'false'])
    expect(has('plugin-failure')).toBe(false)
  })
})

describe('a move that fails', () => {
  const failedMove = (code: string, message: string, over: Partial<PluginJob> = {}) =>
    failed(code, message, { kind: 'move', plugin: 'jira', marketplace: 'M1', ...over })
  const text = () => row('jira').get('[data-test=plugin-failure] p').text()
  async function moveBoth() {
    await inside('jira', 'plugin-move')
    answer(MOVE, accepted())
    hub.jobs = [moving()]
    answerHub()
    await inside('jira', 'plugin-confirm-move')
  }

  it('in some agents: tries those again', async () => {
    const failures = [
      { agent: 'A1', message: 'not there' },
      { agent: 'A2', message: '<b>locked</b>' },
    ]
    await openPlugins({
      agents: two,
      plugins: [theirs(toMove([own('A2')]))],
      jobs: [failedMove('AGENTS_FAILED', '', { failures })],
    })
    expect(text().split('\n')).toEqual([
      "Couldn't move it in agent-A1: not there",
      "Couldn't move it in agent-A2: <b>locked</b>",
    ])
    answer(MOVE, accepted('J2'))
    hub.jobs = [moving({ id: 'J2' })]
    answerHub()
    await inside('jira', 'plugin-try-again')
    expect(confirm().exists()).toBe(false)
    expect(bodies().map((body) => body.agents)).toEqual([['A2']])
  })

  it('in some agents: not where nothing can be moved any more', async () => {
    await openPlugins({
      agents: two,
      plugins: [installed('jira', { agents: states('on', 'off'), move: null })],
      jobs: [
        failedMove('AGENTS_FAILED', '', { failures: [{ agent: 'A1', message: 'not there' }] }),
      ],
    })
    expect(text()).toBe("Couldn't move it in agent-A1: not there")
    expect(has('plugin-try-again')).toBe(false)
  })

  it('in some agents: one with something left to do says why itself', async () => {
    const failures = [{ agent: 'A1', message: 'locked' }]
    await openPlugins({
      agents: two,
      plugins: [
        installed('jira', {
          agents: [{ id: 'A1', state: 'on', pending: { ownLeft: true, error: 'locked' } }],
          move: toMove([own('A1', { alsoHub: true })]),
        }),
      ],
      jobs: [failedMove('AGENTS_FAILED', '', { failures })],
    })
    expect(has('plugin-failure')).toBe(false)
    expect(inRow('jira', 'plugin-left')).toEqual(['agent-A1: Your own copy is still installed.'])
    expect(inRow('jira', 'plugin-left-why')).toEqual(['agent-A1: locked'])
  })

  it('before any agent: tries the ones asked for again', async () => {
    await openPlugins({ agents: two, plugins: [theirs(toMove([own('A1'), own('A2')]))] })
    await moveBoth()
    await change(true, { jobs: [failedMove('DOWNLOAD_FAILED', 'fatal: no')] })
    expect(text()).toBe(texts.pluginDownloadFailed('this computer'))
    expect(inRow('jira', 'plugin-failure-detail')).toEqual(['fatal: no'])
    await inside('jira', 'plugin-try-again')
    expect(confirm().exists()).toBe(false)
    expect(bodies().map((body) => body.agents)).toEqual([
      ['A1', 'A2'],
      ['A1', 'A2'],
    ])
  })

  it('before any agent, asked for elsewhere: asks first', async () => {
    await openPlugins({
      agents: two,
      plugins: [theirs(toMove([own('A1')]))],
      jobs: [failedMove('DOWNLOAD_FAILED', 'fatal: no')],
    })
    await inside('jira', 'plugin-try-again')
    expect(confirm().exists()).toBe(true)
    expect(changes()).toEqual([])
  })

  it('as there is nothing to move: reads the list again', async () => {
    await openPlugins({ agents: two, plugins: [theirs(toMove([own('A1')]))] })
    await inside('jira', 'plugin-move')
    answer(MOVE, error(409, 'NOTHING_TO_MOVE', 'core'))
    hub.plugins = [plugin('jira', { agents: states('off', 'off'), move: null })]
    answerHub()
    calls.length = 0
    await inside('jira', 'plugin-confirm-move')
    expect(sent('GET /api/plugins')).toHaveLength(1)
    expect(button().exists()).toBe(false)
    expect(has('plugin-failure')).toBe(false)
    expect(document.activeElement).toBe(row('jira').element)
  })

  it('as the core refused it: says why, and tries again', async () => {
    await openPlugins({ agents: two, plugins: [theirs(toMove([own('A1'), own('A2')]))] })
    await inside('jira', 'plugin-move')
    answer(MOVE, error(500, 'INTERNAL', 'the core said'))
    await inside('jira', 'plugin-confirm-move')
    expect(text()).toBe('the core said')
    await inside('jira', 'plugin-try-again')
    expect(bodies().map((body) => body.agents)).toEqual([
      ['A1', 'A2'],
      ['A1', 'A2'],
    ])
  })
})

it('a move that changed meanwhile', async () => {
  await openPlugins({ agents: two, plugins: [theirs(toMove([own('A1'), own('A2')]))] })
  await inside('jira', 'plugin-move')
  expect(outcomes()).toEqual([['agent-A1: 1.12.1 → 1.13.0'], ['agent-A2: 1.12.1 → 1.13.0']])
  const gone = own('A2', { blocked: 'other_hub' })
  await change(true, { plugins: [theirs(toMove([own('A1', { version: '1.12.2' }), gone]))] })
  expect(outcomes()).toEqual([
    ['agent-A1: 1.12.2 → 1.13.0'],
    ['agent-A2: stays as it is. Installed by another Alweice Hub.'],
  ])
  expect(focused()).toBe('plugin-cancel-move')
  await change(true, { plugins: [theirs(toMove([gone]))] })
  expect(confirm().exists()).toBe(false)
  expect(document.activeElement).toBe(row('jira').element)
  // It does not open by itself when there is something to move again.
  await change(true, { plugins: [theirs(toMove([own('A1')]))] })
  expect(confirm().exists()).toBe(false)
  expect(changes()).toEqual([])
})

it('why the others cannot be moved', async () => {
  const found = (name: string, over: Partial<OutsidePlugin>): OutsidePlugin => ({
    agent: 'A1',
    kind: 'own',
    name,
    marketplace: null,
    version: '1.0.0',
    enabled: true,
    ...over,
  })
  await openPlugins({
    outside: [
      found('elsewhere', { marketplace: 'team-tools' }),
      found('here', { marketplace: 'market-M1' }),
      found('unsaid', {}),
      found('hub', { kind: 'other_hub', marketplace: 'alweice-hub-x' }),
      found('left', { kind: 'leftover', marketplace: 'alweice-hub-y' }),
    ],
  })
  const why = dialog()
    .findAll('[data-test=outside-plugin]')
    .map((one) => one.findAll('[data-test=plugin-not-moved]').map((line) => line.text()))
  expect(why).toEqual([
    ["Can't move: add team-tools first."],
    ["Can't move: it was installed from market-M1."],
    ["Can't move: add the marketplace it came from first."],
    ["Can't move: it was installed by another Alweice Hub."],
    [],
  ])
})

it('a Hub that cannot move plugins', async () => {
  await openWith(machine('a'))
  hub.agents = two
  hub.plugins = [
    plugin('jira', { agents: states('outside_on', 'off') }),
    installed('docs', { agents: states('on', 'off') }),
    plugin('stuck', { install: 'settings', agents: states('outside_on', 'off') }),
  ]
  hub.outside = [
    { agent: 'A1', name: 'mine', marketplace: 'team-tools', version: null, enabled: true },
  ]
  const { checks: _, ...body } = listed().body
  answer(`GET ${remote('a')}/plugins`, { status: 200, body })
  await pick('box-a')
  expect(rowNames()).toEqual(['docs', 'jira', 'stuck'])
  expect(switchesIn('docs')).toHaveLength(2)
  expect(chipsIn('jira')).toEqual(['agent-A1: your copy · On'])
  for (const test of ['plugin-move', 'plugin-not-moved', 'plugin-update', 'plugin-settle']) {
    expect(has(test)).toBe(false)
  }
  expect(dialog().findAll('[data-test=outside-plugin]')).toHaveLength(1)
  expect(inRow('stuck', 'plugin-why')).toEqual(["Can't install: it needs settings."])
})
