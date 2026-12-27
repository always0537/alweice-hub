// The plugins page (PRD-63, PRD-64): the three tabs, and in the last one an agent at a time. What the
// Hub knows is there at once; each agent answers in its own time.
import { describe, expect, it } from 'vitest'
import type { FoundPlugin, Installable, MoveBlocked } from '../src/plugins'
import { answer, calls, later, openSection, settle } from './harness'
import {
  accepted,
  agent,
  agentTab,
  answerHub,
  canInstall,
  change,
  dialog,
  found,
  goTo,
  goToAgent,
  has,
  hub,
  inOutside,
  inRow,
  inside,
  installed,
  isOff,
  job,
  LIST,
  market,
  move,
  openPlugins,
  outside,
  outsideKey,
  outsideRow,
  outsideRows,
  panelOf,
  plugin,
  press,
  row,
  sent,
  type Side,
  states,
  switchesIn,
  switchOf,
  tabOf,
  textOf,
  two,
  unread,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const SIDES: Side[] = ['installed', 'not-installed', 'outside']
const namesIn = (side: Side) =>
  panelOf(side)
    .findAll('[data-test=plugin], [data-test=outside-plugin]')
    .map((one) => one.attributes('data-name'))
const labels = () => SIDES.map((side) => tabOf(side).text())
const agentLabels = () => dialog().findAll('[data-test=outside-agent]').map((one) => one.text())
const chosen = () => SIDES.filter((side) => tabOf(side).attributes('aria-selected') === 'true')
const search = (text: string) => dialog().get('[data-test=plugin-search]').setValue(text)
const three = [...two, agent('A3')]
const asksOf = () => calls.filter((c) => c.path.includes('/outside/')).map((c) => c.path.slice(-2))

describe('what the Hub knows', () => {
  it('shows what the Hub knows at once', async () => {
    const list = later()
    await openPlugins({
      agents: two,
      marketplaces: [market('M1'), market('M2')],
      plugins: [installed('jira', { version: '1.2.0', agents: states('on', 'off') }), plugin('docs')],
    })
    // Closed and opened again, with agents that do not answer.
    await dialog().get('button[aria-label=Close]').trigger('click')
    answer(LIST, list.reply)
    for (const id of ['A1', 'A2']) answer(outsideKey(id), 'pending')
    await openSection('plugins')
    // The place is there before what goes in it, and does not say that it waits.
    expect(labels()).toEqual(['Installed', 'Not installed', 'Outside'])
    expect(textOf('settings-heading')).toBe('Plugins')
    expect(has('plugins-loading')).toBe(false)

    const { outside: _, ...body } = structuredClone(hub)
    list.give({ status: 200, body })
    await settle()
    expect(labels()).toEqual(['Installed (1)', 'Not installed (1)', 'Outside'])
    expect(dialog().findAll('[data-test=marketplace]')).toHaveLength(2)
    expect(inRow('jira', 'plugin-facts')).toEqual(['market-M1 · 1.2.0'])
    expect(switchesIn('jira').map((one) => one.attributes('aria-checked'))).toEqual(['true', 'false'])
    expect(canInstall('docs')).toBe(true)
    expect(has('plugins-loading')).toBe(false)
    const TURN = 'PUT /api/plugins/installed/jira/agents/A1'
    answer(TURN, 'pending')
    await switchOf('jira', 'A1').trigger('click')
    await settle()
    expect(sent(TURN)).toHaveLength(1)
  })

  it('one agent does not hold up the others', async () => {
    const slow = later()
    await openPlugins({
      agents: [...three, agent('A4', { available: false, reason: 'CLI not found.' })],
      plugins: [plugin('docs')],
    })
    answer(outsideKey('A1'), slow.reply)
    answer(outsideKey('A2'), { status: 200, body: unread('It <b>timed</b> out.') })
    answer(outsideKey('A3'), { status: 200, body: outside(found('mine'), found('yours')) })
    await dialog().get('button[aria-label=Close]').trigger('click')
    calls.length = 0
    await openSection('plugins')
    expect(asksOf()).toEqual(['A1', 'A2', 'A3'])

    await goTo('outside')
    expect(agentLabels()).toEqual(['agent-A1', 'agent-A2', 'agent-A3 (2)', 'agent-A4'])
    expect(tabOf('outside').text()).toBe('Outside')
    expect(textOf('outside-asking')).toBe('Asking agent-A1 for its plugins…')
    expect(dialog().get('[data-test=outside-asking]').attributes('role')).toBe('status')
    await goToAgent('A3')
    expect(namesIn('outside')).toEqual(['mine', 'yours'])
    await goToAgent('A4')
    expect(textOf('outside-unavailable')).toBe("agent-A4 isn't available: CLI not found.")
    expect(has('outside-retry')).toBe(false)
    await goToAgent('A2')
    expect(textOf('outside-error')).toBe("Couldn't read agent-A2's plugins: It <b>timed</b> out.")

    slow.give({ status: 200, body: outside(found('late')) })
    await settle()
    // Every agent that can be asked has answered.
    expect(tabOf('outside').text()).toBe('Outside (3)')

    calls.length = 0
    answer(outsideKey('A2'), { status: 200, body: outside() })
    await press('outside-retry')
    expect(calls.map((c) => c.path)).toEqual(['/api/plugins/outside/A2'])
    expect(has('outside-error')).toBe(false)
    expect(textOf('outside-none')).toBe('agent-A2 has no plugins outside the Hub.')
    expect(agentLabels()[1]).toBe('agent-A2 (0)')
  })

  it('says that there is no agent', async () => {
    await openPlugins({ agents: [], plugins: [plugin('jira', { agents: [] })] })
    await goTo('outside')
    expect(textOf('outside-no-agents')).toBe('Add an agent in Agent settings first.')
  })
})

describe('Outside, one agent at a time', () => {
  it('shows the first agent, then the one that is chosen', async () => {
    await openPlugins({
      agents: two,
      outside: {
        A1: outside(found('mine', { marketplace: 'team-tools' }), found('unsaid', { marketplace: null })),
        A2: outside(found('theirs', { enabled: false })),
      },
    })
    await goTo('outside')
    expect(agentLabels()).toEqual(['agent-A1 (2)', 'agent-A2 (1)'])
    expect(namesIn('outside')).toEqual(['mine', 'unsaid'])
    expect(inOutside('mine', 'plugin-facts')).toEqual(['team-tools · On'])
    expect(inOutside('unsaid', 'plugin-facts')).toEqual(['Unknown marketplace · On'])
    // It is not the Hub's to switch.
    expect(outsideRow('mine').find('[role=switch]').exists()).toBe(false)

    agentTab('A1').element.focus()
    await agentTab('A1').trigger('keydown', { key: 'ArrowRight' })
    expect(document.activeElement).toBe(agentTab('A2').element)
    expect(agentTab('A2').attributes('aria-selected')).toBe('true')
    expect(namesIn('outside')).toEqual(['theirs'])
    expect(inOutside('theirs', 'plugin-facts')).toEqual(['market-M1 · Off'])
    await agentTab('A2').trigger('keydown', { key: 'ArrowRight' })
    expect(document.activeElement).toBe(agentTab('A1').element)
  })

  it('tells two of one name apart', async () => {
    const jira = [found('jira', { marketplace: 'one' }), found('jira', { marketplace: 'two' })]
    await openPlugins({ outside: { A1: outside(...jira) } })
    await goTo('outside')
    expect(outsideRows().map((one) => one.get('[data-test=plugin-facts]').text())).toEqual([
      'one · On',
      'two · On',
    ])
  })
})

describe("why it can't be moved", () => {
  it.each<[MoveBlocked | 'from the future', Partial<FoundPlugin>, string]>([
    ['extras', { extras: ['agents'] }, "It also has agents, which the Hub can't install."],
    [
      'extras',
      { extras: ['agents', 'hooks', 'shared files'] },
      "It also has agents and hooks, which the Hub can't install.",
    ],
    [
      'extras',
      { extras: ['shared files'] },
      "Its skills share files outside their folders, which the Hub can't install.",
    ],
    ['settings', {}, "It needs settings, which the Hub can't ask for."],
    ['dependencies', {}, "It needs other plugins, which the Hub can't install with it."],
    ['empty', {}, 'It has no skills or MCP servers.'],
    ['source', {}, "Its marketplace keeps it in a place the Hub can't download from."],
    ['unreadable', {}, "The Hub couldn't read this plugin in its marketplace."],
    ['same_name', {}, 'Another plugin named "jira" is installed from the Hub.'],
    [
      'no_marketplace',
      { marketplace: 'team-tools' },
      'Its marketplace, team-tools, is not in the Hub. Add it in Marketplaces first.',
    ],
    ['not_offered', {}, "market-M1 in the Hub doesn't have this plugin."],
    [
      'unknown_source',
      { marketplace: null },
      "agent-A1 doesn't say where it came from, and no marketplace in the Hub has it.",
    ],
    ['other_hub', { kind: 'other_hub' }, 'Installed by another Alweice Hub.'],
    [
      'leftover',
      { kind: 'leftover' },
      'This is an old copy from this Hub. Remove it in agent-A1.',
    ],
    ['cant_use', {}, "agent-A1 can't use this plugin's MCP server."],
    ['from the future', {}, "The Hub can't move this plugin."],
  ])('%s', async (blocked, over, why) => {
    const stuck = found('jira', { blocked: blocked as MoveBlocked, ...over })
    await openPlugins({ outside: { A1: outside(stuck, found('docs', { move: move('docs') })) } })
    await goTo('outside')
    const actions = (name: string) => [
      ...inOutside(name, 'plugin-cant-move'),
      ...inOutside(name, 'plugin-move'),
    ]
    expect(actions('jira')).toEqual(["Can't move"])
    expect(inOutside('jira', 'plugin-why')).toEqual([why])
    expect(outsideRow('jira').get('[data-test=info-tip]').attributes('aria-label')).toBe('About jira')
    expect(actions('docs')).toEqual(['Move to Hub'])
    expect(outsideRow('docs').find('[data-test=info-tip]').exists()).toBe(false)
  })
})

describe("why it can't be installed", () => {
  const actions = () => [...inRow('jira', 'plugin-install'), ...inRow('jira', 'plugin-cant-install')]

  it.each<[Installable, string[], string]>([
    ['extras', ['hooks'], "It also has hooks, which the Hub can't install."],
    [
      'extras',
      ['agents', 'hooks', 'commands', 'shared files'],
      "It also has agents, hooks and commands, which the Hub can't install.",
    ],
    [
      'extras',
      ['shared files'],
      "Its skills share files outside their folders, which the Hub can't install.",
    ],
    ['settings', [], "It needs settings, which the Hub can't ask for."],
    ['dependencies', [], "It needs other plugins, which the Hub can't install with it."],
    ['empty', [], 'It has no skills or MCP servers.'],
    ['source', [], "Its marketplace keeps it in a place the Hub can't download from."],
    ['unreadable', [], "The Hub couldn't read this plugin in its marketplace."],
    ['same_name', [], 'Another plugin named "jira" is installed from the Hub.'],
  ])('%s %s', async (install, extras, why) => {
    await openPlugins({ plugins: [plugin('jira', { install, extras })] })
    expect(actions()).toEqual(["Can't install"])
    expect(inRow('jira', 'plugin-why')).toEqual([why])
  })

  it('not checked is no reason', async () => {
    const unknown = { version: null, skills: null, mcpServers: null, claudeOnlyText: null }
    await openPlugins({
      plugins: [
        plugin('jira', { install: 'unchecked', ...unknown }),
        // Installed, and its marketplace was refreshed since.
        installed('docs', { install: 'unchecked' }),
      ],
    })
    expect(actions()).toEqual(['Install'])
    expect(inRow('jira', 'plugin-facts')).toEqual(['market-M1'])
    expect(inRow('jira', 'plugin-why')).toEqual([])
    expect(inRow('jira', 'plugin-unchecked')).toEqual([
      'Not checked yet. The Hub downloads and checks it first.',
    ])
    expect(inRow('docs', 'plugin-unchecked')).toEqual([])
    expect(canInstall('docs')).toBe(false)
  })

  const gone = agent('A3', { available: false, reason: 'CLI not found.' })
  const mine = outside(found('Jira'))
  it.each<[string, Partial<typeof hub>, string | null]>([
    ['no agent', { agents: [] }, 'Add an agent in Agent settings first.'],
    [
      'each that is available has its own',
      { agents: [...two, gone], outside: { A1: mine, A2: mine } },
      'Every agent has its own copy. Move one of them to the Hub instead.',
    ],
    ['one has its own, the other not', { agents: two, outside: { A1: mine } }, null],
    [
      'one has its own, the other cannot use it',
      { agents: two, outside: { A2: mine }, plugins: [plugin('jira', { agents: states('cant_use', 'unknown') })] },
      'None of your agents can use this plugin now.',
    ],
    ['none is available', { agents: [gone] }, 'None of your agents can use this plugin now.'],
    ['one cannot be read', { agents: two, outside: { A1: unread('no'), A2: mine } }, null],
    [
      'what this Hub left there is no copy of its own',
      { outside: { A1: outside(found('jira', { kind: 'leftover', blocked: 'leftover' })) } },
      null,
    ],
  ])('by the agents: %s', async (_, over, why) => {
    await openPlugins({ plugins: [plugin('jira')], ...over })
    expect(actions()).toEqual([why === null ? 'Install' : "Can't install"])
    expect(inRow('jira', 'plugin-why')).toEqual(why === null ? [] : [why])
  })
})

describe('an agent with its own copy', () => {
  it("goes to the agent's own copy", async () => {
    await openPlugins({
      agents: three,
      plugins: [plugin('jira'), plugin('docs')],
      outside: { A2: outside(found('jira')) },
    })
    expect(inRow('jira', 'plugin-own-copy')).toEqual(['agent-A2 has its own copy'])
    expect(inRow('docs', 'plugin-own-copy')).toEqual([])
    await goTo('not-installed')
    await inside('jira', 'info-tip')
    await inside('jira', 'plugin-own-copy')
    expect(chosen()).toEqual(['outside'])
    expect(document.activeElement).toBe(agentTab('A2').element)
    expect(agentTab('A2').attributes('aria-selected')).toBe('true')
    expect(namesIn('outside')).toEqual(['jira'])
    expect(row('jira').get('[data-test=info-tip]').attributes('aria-expanded')).toBe('false')
  })
})

describe('the tabs', () => {
  it('each plugin of the Hub is in one of the first two', async () => {
    await openPlugins({
      plugins: [plugin('offered'), plugin('stuck', { install: 'settings' }), installed('hubs')],
      outside: { A1: outside(found('elsewhere'), found('offered')) },
    })
    expect(SIDES.map(namesIn)).toEqual([['hubs'], ['offered', 'stuck'], ['elsewhere', 'offered']])
    expect(labels()).toEqual(['Installed (1)', 'Not installed (2)', 'Outside (2)'])
  })

  it('one shows at a time, and the keyboard goes from one to the other', async () => {
    await openPlugins({ plugins: [installed('jira'), plugin('docs')] })
    expect(dialog().get('[role=tablist]').attributes('aria-label')).toBe('Plugins')
    for (const side of SIDES) {
      expect(tabOf(side).attributes('aria-controls')).toBe(panelOf(side).attributes('id'))
      expect(panelOf(side).attributes('aria-labelledby')).toBe(tabOf(side).attributes('id'))
    }
    tabOf('installed').element.focus()
    for (const [key, side] of [
      ['ArrowRight', 'not-installed'],
      ['ArrowRight', 'outside'],
      ['ArrowRight', 'installed'],
      ['ArrowLeft', 'outside'],
      ['Home', 'installed'],
      ['End', 'outside'],
      ['ArrowLeft', 'not-installed'],
    ] as const) {
      await tabOf(chosen()[0]!).trigger('keydown', { key })
      expect(chosen()).toEqual([side])
      expect(document.activeElement).toBe(tabOf(side).element)
      expect(tabOf(side).attributes('tabindex')).toBe('0')
      expect(SIDES.filter((one) => panelOf(one).isVisible())).toEqual([side])
    }
  })

  it('starts at the first, whatever is in it, and stays there', async () => {
    await openPlugins({ plugins: [plugin('docs')], outside: { A1: outside(found('mine')) } })
    expect(chosen()).toEqual(['installed'])
    expect(textOf('no-plugins-here')).toBe('No plugins are installed.')
    await change(true, { plugins: [installed('docs'), installed('new')] })
    expect(chosen()).toEqual(['installed'])
  })

  it('a plugin stays in its place when it is installed', async () => {
    await openPlugins({ plugins: [plugin('jira'), plugin('docs')] })
    await goTo('not-installed')
    const place = row('jira').element
    answer('POST /api/plugins/installed', accepted())
    hub.jobs = [job({ plugin: 'jira', marketplace: 'M1', step: 'installing' })]
    answerHub()
    await inside('jira', 'plugin-install')
    await change(true, { jobs: [], plugins: [installed('jira'), plugin('docs')] })
    expect(namesIn('not-installed')).toEqual(['jira', 'docs'])
    expect(row('jira').element).toBe(place)
    expect(switchesIn('jira')).toHaveLength(1)
    // Pressing the tab that shows is no change of tabs.
    await goTo('not-installed')
    expect(namesIn('not-installed')).toEqual(['jira', 'docs'])

    await goTo('installed')
    expect([namesIn('installed'), namesIn('not-installed')]).toEqual([['jira'], ['docs']])
    expect(labels().slice(0, 2)).toEqual(['Installed (1)', 'Not installed (1)'])
  })

  it('a plugin stays in its place when it is removed', async () => {
    await openPlugins({ plugins: [installed('jira'), installed('docs')] })
    answer('DELETE /api/plugins/installed/jira', accepted())
    hub.jobs = [job({ kind: 'remove', plugin: 'jira', marketplace: 'M1', step: 'removing' })]
    answerHub()
    await inside('jira', 'plugin-remove')
    await inside('jira', 'plugin-confirm-remove')
    await change(true, { jobs: [], plugins: [plugin('jira'), installed('docs')] })
    expect(namesIn('installed')).toEqual(['jira', 'docs'])
    expect(inRow('jira', 'plugin-install')).toEqual(['Install'])
    await goTo('not-installed')
    await goTo('installed')
    expect([namesIn('installed'), namesIn('not-installed')]).toEqual([['docs'], ['jira']])
  })

  it('a plugin stays in its place when it is moved', async () => {
    await openPlugins({
      plugins: [plugin('jira'), plugin('docs')],
      outside: { A1: outside(found('jira', { move: move('jira') })) },
      jobs: [job({ kind: 'move', plugin: 'jira', marketplace: 'M1', step: 'moving' })],
    })
    await goTo('outside')
    await change(true, { jobs: [], plugins: [installed('jira'), plugin('docs')], outside: {} })
    expect(namesIn('not-installed')).toEqual(['jira', 'docs'])
    await goTo('installed')
    expect(namesIn('installed')).toEqual(['jira'])
  })

  it('a search counts everywhere', async () => {
    await openPlugins({
      agents: two,
      marketplaces: [market('M1'), market('M2')],
      plugins: [installed('jira'), plugin('docs', { marketplace: 'M2' }), plugin('docs-too')],
      outside: {
        A1: outside(found('docs'), found('mine', { marketplace: 'docs-market' }), found('chat')),
        A2: outside(found('unsaid', { marketplace: null })),
      },
    })
    await search('docs')
    expect(labels()).toEqual(['Installed (0)', 'Not installed (2)', 'Outside (2)'])
    expect(agentLabels()).toEqual(['agent-A1 (2)', 'agent-A2 (0)'])
    expect(textOf('no-plugins-match')).toBe('No plugins match "docs".')
    await goTo('not-installed')
    expect(panelOf('not-installed').find('[data-test=no-plugins-match]').exists()).toBe(false)
    expect(namesIn('not-installed')).toEqual(['docs', 'docs-too'])
    await goTo('outside')
    expect(namesIn('outside')).toEqual(['docs', 'mine'])
    await goToAgent('A2')
    expect(textOf('outside-none')).toBe('No plugins match "docs".')
    // By the marketplace, too.
    await search('unknown')
    expect(namesIn('outside')).toEqual(['unsaid'])
    await search('MARKET-m2')
    expect(labels()).toEqual(['Installed (0)', 'Not installed (1)', 'Outside (0)'])
  })

  it('says when there is nothing in one', async () => {
    const said = (side: Side) =>
      panelOf(side).findAll('[data-test=no-plugins-here]').map((one) => one.text())
    await openPlugins({ plugins: [plugin('jira')] })
    expect(said('installed')).toEqual(['No plugins are installed.'])
    expect(said('not-installed')).toEqual([])
    await change(true, { plugins: [installed('jira')] })
    await goTo('not-installed')
    expect(said('installed')).toEqual([])
    expect(said('not-installed')).toEqual(['Every plugin is installed.'])
    // Nothing is offered: then that is not so.
    await change(true, { plugins: [] })
    expect(said('not-installed')).toEqual([])
  })

  it('updates all of them only from the first', async () => {
    const update = { version: '2.0.0', blocked: null, extras: [], addsMcpServers: 0 }
    await openPlugins({
      plugins: [installed('jira', { update }), installed('docs', { update }), plugin('chat')],
    })
    expect(textOf('plugin-update-all')).toBe('Update all (2)')
    for (const side of ['not-installed', 'outside'] as const) {
      await goTo(side)
      expect(has('plugin-update-all')).toBe(false)
    }
  })
})

it('a row that is moved leaves the focus on its agent', async () => {
  const jira = found('jira', { move: move('jira') })
  const theirs = { A1: outside(found('docs')), A2: outside(jira, found('docs')) }
  await openPlugins({ agents: two, plugins: [plugin('jira')], outside: theirs })
  await goTo('outside')
  await goToAgent('A2')
  const button = outsideRow('jira').get<HTMLElement>('[data-test=plugin-move]')
  button.element.focus()
  await change(false, { jobs: [job({ kind: 'move', plugin: 'jira', marketplace: 'M1', step: 'moving' })] })
  expect(isOff(button)).toBe(true)
  await change(true, {
    jobs: [],
    plugins: [installed('jira', { agents: states('on', 'on') })],
    outside: { ...theirs, A2: outside(found('docs')) },
  })
  expect(namesIn('outside')).toEqual(['docs'])
  expect(document.activeElement).toBe(agentTab('A2').element)
})
