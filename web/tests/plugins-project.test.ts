// The plugins page about one project (PRD-64): choosing it, its switches, what is wrong there, and the
// plugins only it has.
import { describe, expect, it } from 'vitest'
import type {
  FoundPlugin,
  HubAgent,
  MoveBlocked,
  OutsideMove,
  Plugin,
  PluginProject,
  PluginState,
} from '../src/plugins'
import { answer, calls, error, later, settle } from './harness'
import {
  accepted,
  agent,
  agentTab,
  answerHub,
  change,
  changes,
  dialog,
  event,
  failed,
  found,
  goTo,
  has,
  type Hub,
  hub,
  inOutside,
  inRow,
  installed,
  isOff,
  job,
  LIST,
  machine,
  move,
  openPlugins,
  openWith,
  outside,
  outsideKey,
  outsideRow,
  outsideRows,
  pick,
  plugin,
  pressOutside,
  row,
  rowNames,
  sent,
  states,
  tabOf,
  textOf,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const PUT = 'PUT /api/plugins/project'
const HUB = 'd:\\work\\hub\\.git'
const WEB = 'd:\\work\\web\\.git'
const project = (key: string, over: Partial<PluginProject> = {}): PluginProject => ({
  key,
  name: 'hub',
  root: key.replace('d:', 'D:').replace('\\.git', ''),
  set: {},
  problems: {},
  ...over,
})
const codex = (id: string, over: Partial<HubAgent> = {}) =>
  agent(id, { kind: 'codex', kindName: 'Codex', ...over })
const saved = (set: boolean | null, ...problems: string[]) => ({
  status: 200,
  body: { set, problems },
})

const select = () => dialog().find<HTMLElement>('[data-test=plugins-project] button')
const options = () => dialog().findAll('[data-test=plugins-project] [role=option]')
async function choose(nth: number) {
  await select().trigger('click')
  await settle()
  await options()[nth]!.trigger('mousedown')
  await settle()
}
const line = (name: string) => dialog().get<HTMLElement>(`[data-test=project-switches][data-name=${name}]`)
const lines = () => dialog().findAll('[data-test=project-switches]')
const kinds = (name: string) => line(name).findAll('[data-test=plugin-kind]')
const chip = (name: string, kind: string) =>
  line(name).get<HTMLButtonElement>(`[data-kind=${kind}] button`)
const onOf = (name: string, kind: string) => {
  const mark = chip(name, kind).find('[data-test=chip-check], [data-test=chip-unknown]')
  if (!mark.exists()) return 'off'
  return mark.attributes('data-test') === 'chip-check' ? 'on' : 'unknown'
}
const isBusy = (name: string, kind: string) => chip(name, kind).attributes('aria-busy') === 'true'
const press = async (name: string, kind: string) => {
  await chip(name, kind).trigger('click')
  await settle()
}
const said = (name: string, test: string) =>
  line(name)
    .findAll(`[data-test=${test}]`)
    .map((one) => one.text())
const useDefault = (name: string) => line(name).find<HTMLElement>('[data-test=plugin-use-default]')
const bodies = () => sent(PUT).map((call) => JSON.parse(call.body!))

/** Open on one project; two accounts of one kind, and another kind. */
async function start(over: Partial<Hub> = {}, own: Partial<PluginProject> = {}) {
  await openPlugins({
    agents: [agent('A1', { name: 'work' }), codex('A2'), agent('A3', { name: 'weichung' })],
    plugins: [installed('jira', { agents: states('on', 'off', 'on') })],
    projects: [project(HUB, own)],
    ...over,
  })
  await choose(1)
}

describe('picks a project', () => {
  const both = [project(WEB), project(HUB)]

  it('all of them first, then in the order of the core, with where they are', async () => {
    await openPlugins({ projects: both })
    expect(select().text()).toBe('All projects')
    expect(options().map((one) => one.text())).toEqual([
      'All projects',
      'hubD:\\work\\web',
      'hubD:\\work\\hub',
    ])
    const label = dialog().get('[data-test=plugins-project] .sr-only')
    expect(label.text()).toBe('Project')
    // Above the tabs.
    const order = select().element.compareDocumentPosition(tabOf('installed').element)
    expect(order & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    await choose(2)
    expect(select().text()).toBe('hub')
    expect(options()[2]!.attributes('aria-selected')).toBe('true')
  })

  it.each([[[]], [undefined]])('not without projects: %s', async (projects) => {
    await openPlugins({ projects, plugins: [installed('jira')] })
    expect(has('plugins-project')).toBe(false)
    expect(rowNames()).toEqual(['jira'])
  })

  it('goes back to all of them when it is gone', async () => {
    await start({ projects: both })
    expect(lines()).toHaveLength(1)
    await change(true, { projects: [project(HUB)] })
    expect(select().text()).toBe('All projects')
    expect(lines()).toHaveLength(0)
    expect(rowNames()).toEqual(['jira'])
  })

  it('goes back to all of them on another machine', async () => {
    hub.projects = both
    await openWith(machine('a'))
    answerHub('a')
    await choose(1)
    expect(select().text()).toBe('hub')
    await pick('box-a')
    expect(select().text()).toBe('All projects')
  })
})

describe("a project's switches", () => {
  it('one for each kind of agent, as all projects have it', async () => {
    await start()
    expect(kinds('jira').map((one) => one.text())).toEqual(['Claude Code', 'Codex'])
    expect([onOf('jira', 'claude'), onOf('jira', 'codex')]).toEqual(['on', 'off'])
    expect(said('jira', 'plugin-facts')).toEqual(['market-M1 · 1.0.0'])
    expect(has('plugin-set')).toBe(false)
    expect(useDefault('jira').exists()).toBe(false)
  })

  it('follow all projects when those change, but for what is set', async () => {
    await start({}, { set: { codex: { jira: false } } })
    await change(true, { plugins: [installed('jira', { agents: states('off', 'on', 'off') })] })
    expect([onOf('jira', 'claude'), onOf('jira', 'codex')]).toEqual(['off', 'off'])
  })

  it('go before all projects where they are set', async () => {
    await start({}, { set: { claude: { jira: false }, codex: { jira: true, other: false } } })
    expect([onOf('jira', 'claude'), onOf('jira', 'codex')]).toEqual(['off', 'on'])
  })

  it('a plugin with the name of something every object has', async () => {
    await start(
      { plugins: [installed('constructor', { agents: states('on', 'off', 'on') })] },
      { set: { claude: {} } },
    )
    expect(onOf('constructor', 'claude')).toBe('on')
    expect(has('plugin-set')).toBe(false)
  })
})

describe('follows all projects', () => {
  const NOT_ALIKE = 'Without a setting here: work is on, weichung is off.'
  it.each<[string, PluginState, PluginState, string, string[]]>([
    ['both on', 'on', 'on', 'on', []],
    ['both off', 'off', 'off', 'off', []],
    ['not alike', 'on', 'off', 'unknown', [NOT_ALIKE]],
    [
      'one is not known',
      'on',
      'unknown',
      'unknown',
      ['Without a setting here: work is on, weichung is not known.'],
    ],
    [
      'one is not available',
      'unavailable',
      'off',
      'unknown',
      ['Without a setting here: work is not known, weichung is off.'],
    ],
    [
      'neither is known',
      'unknown',
      'unknown',
      'unknown',
      ['Without a setting here: work is not known, weichung is not known.'],
    ],
  ])('%s', async (_, first, second, shown, hints) => {
    await start({ plugins: [installed('jira', { agents: states(first, 'off', second) })] })
    expect(onOf('jira', 'claude')).toBe(shown)
    expect(said('jira', 'plugin-kind-hint')).toEqual(hints)
    expect(isOff(chip('jira', 'claude'))).toBe(false)
    answer(PUT, 'pending')
    await press('jira', 'claude')
    expect(bodies()).toEqual([{ project: HUB, kind: 'claude', plugin: 'jira', on: shown !== 'on' }])
  })

  it('none of them can use it: takes no press, whatever is set', async () => {
    await start(
      { plugins: [installed('jira', { agents: states('cant_use', 'on', 'cant_use') })] },
      { set: { claude: { jira: true } } },
    )
    expect(onOf('jira', 'claude')).toBe('off')
    expect(isOff(chip('jira', 'claude'))).toBe(true)
    expect(said('jira', 'plugin-kind-hint')).toEqual([
      "Claude Code can't use this plugin's MCP server.",
    ])
    await press('jira', 'claude')
    expect(changes()).toEqual([])
  })

  it('a setting says it for all of them', async () => {
    await start(
      { plugins: [installed('jira', { agents: states('on', 'off', 'unknown') })] },
      { set: { claude: { jira: false } } },
    )
    expect(onOf('jira', 'claude')).toBe('off')
    expect(said('jira', 'plugin-kind-hint')).toEqual([])
  })
})

describe('sets a project', () => {
  it('shows at once, and tells what is set', async () => {
    await start()
    const slow = later()
    answer(PUT, slow.reply)
    await press('jira', 'claude')
    expect(bodies()).toEqual([{ project: HUB, kind: 'claude', plugin: 'jira', on: false }])
    expect(onOf('jira', 'claude')).toBe('off')
    expect(isBusy('jira', 'claude')).toBe(true)
    slow.give(saved(false))
    await settle()
    expect(onOf('jira', 'claude')).toBe('off')
    expect(isBusy('jira', 'claude')).toBe(false)
    expect(said('jira', 'plugin-set')).toEqual(['Set for this project: Claude Code'])
    expect(chip('jira', 'claude').attributes('aria-label')).toBe('Claude Code, set for this project')
    expect(chip('jira', 'claude').find('[data-test=chip-mark]').exists()).toBe(true)
    expect(chip('jira', 'codex').attributes('aria-label')).toBe('Codex')
    expect(chip('jira', 'codex').find('[data-test=chip-mark]').exists()).toBe(false)
    answer(PUT, saved(true))
    await press('jira', 'codex')
    expect(said('jira', 'plugin-set')).toEqual(['Set for this project: Claude Code, Codex'])
  })

  it('stays when a reading that began before says what was', async () => {
    await start()
    const [list, put] = [later(), later()]
    answer(LIST, list.reply)
    answer(PUT, put.reply)
    await press('jira', 'claude')
    const { outside: _, ...before } = structuredClone(hub)
    await event('plugins.changed', { done: true })
    put.give(saved(false))
    await settle()
    list.give({ status: 200, body: before })
    await settle()
    expect(onOf('jira', 'claude')).toBe('off')
    // A later one counts, as when another page changed it.
    await change(true)
    expect(onOf('jira', 'claude')).toBe('on')
  })

  it('Use default takes back all that is set in the row', async () => {
    await start({}, { set: { claude: { jira: false }, codex: { jira: true } } })
    answer(PUT, 'pending')
    useDefault('jira').element.focus()
    await useDefault('jira').trigger('click')
    await settle()
    expect(bodies()).toEqual([
      { project: HUB, kind: 'claude', plugin: 'jira', on: null },
      { project: HUB, kind: 'codex', plugin: 'jira', on: null },
    ])
    expect([onOf('jira', 'claude'), onOf('jira', 'codex')]).toEqual(['on', 'off'])
    expect(has('plugin-set')).toBe(false)
    expect(useDefault('jira').exists()).toBe(false)
    expect(document.activeElement).toBe(line('jira').element)
  })

  it('Use default: one that fails leaves the others', async () => {
    await start({}, { set: { claude: { jira: false }, codex: { jira: true } } })
    answer(PUT, saved(null), error(500, 'INTERNAL', 'disk full'))
    await useDefault('jira').trigger('click')
    await settle()
    expect([onOf('jira', 'claude'), onOf('jira', 'codex')]).toEqual(['on', 'on'])
    expect(said('jira', 'plugin-set')).toEqual(['Set for this project: Codex'])
    expect(said('jira', 'plugin-not-saved')).toEqual(["Couldn't save: disk full"])
  })
})

describe('a setting that fails', () => {
  const FULL = error(507, 'DISK_FULL', '<b>disk full</b>')

  it('pressed again meanwhile: one request at a time, and the last press counts', async () => {
    await start()
    const [first, second] = [later(), later()]
    answer(PUT, first.reply, second.reply)
    await press('jira', 'claude')
    await press('jira', 'claude')
    expect(onOf('jira', 'claude')).toBe('on')
    expect(bodies().map(({ on }) => on)).toEqual([false])
    first.give(saved(false))
    await settle()
    expect(bodies().map(({ on }) => on)).toEqual([false, true])
    expect(onOf('jira', 'claude')).toBe('on')
    second.give(saved(true))
    await settle()
    expect(isBusy('jira', 'claude')).toBe(false)
    expect(onOf('jira', 'claude')).toBe('on')
  })

  it('pressed back to what the first made of it: nothing is left to ask for', async () => {
    await start()
    const first = later()
    answer(PUT, first.reply)
    for (let i = 0; i < 3; i++) await press('jira', 'claude')
    first.give(saved(false))
    await settle()
    expect(bodies()).toHaveLength(1)
    expect(onOf('jira', 'claude')).toBe('off')
    expect(isBusy('jira', 'claude')).toBe(false)
  })

  it('goes on after the page is closed', async () => {
    await start()
    const first = later()
    answer(PUT, first.reply, saved(true))
    await press('jira', 'claude')
    await press('jira', 'claude')
    await dialog().get('[aria-label=Close]').trigger('click')
    first.give(saved(false))
    await settle()
    expect(bodies().map(({ on }) => on)).toEqual([false, true])
  })

  it('is taken back, says why, until the next press', async () => {
    await start()
    answer(PUT, FULL)
    await press('jira', 'claude')
    expect(onOf('jira', 'claude')).toBe('on')
    expect(said('jira', 'plugin-not-saved')).toEqual(["Couldn't save: <b>disk full</b>"])
    expect(has('plugin-set')).toBe(false)
    answer(PUT, 'pending')
    await press('jira', 'codex')
    expect(said('jira', 'plugin-not-saved')).toEqual([])
  })

  it('and something else was pressed meanwhile: that counts, and nothing is said', async () => {
    await start({}, { set: { claude: { jira: true } } })
    const first = later()
    answer(PUT, first.reply)
    await press('jira', 'claude')
    await press('jira', 'claude')
    first.give(FULL)
    await settle()
    expect(bodies()).toHaveLength(1)
    expect(onOf('jira', 'claude')).toBe('on')
    expect(said('jira', 'plugin-not-saved')).toEqual([])
  })

  it.each([
    ['not there any more', 404, 'NOT_FOUND'],
    ['being removed', 409, 'PLUGIN_REMOVING'],
  ])('%s: reads the list again, and says nothing', async (_, status, code) => {
    await start()
    calls.length = 0
    answer(PUT, error(status, code, 'no'))
    await press('jira', 'claude')
    expect(sent(LIST)).toHaveLength(1)
    expect(onOf('jira', 'claude')).toBe('on')
    expect(said('jira', 'plugin-not-saved')).toEqual([])
  })
})

describe('only switches in a project', () => {
  const newer = { version: '2.0.0', blocked: null, extras: [], addsMcpServers: 1 }
  const some = (over: Partial<Plugin> = {}) =>
    ['jira', 'docs'].map((name) =>
      installed(name, { agents: states('on', 'off', 'on'), update: newer, ...over }),
    )

  it('no updating, no removing, and nothing of what failed for all projects', async () => {
    await start({ plugins: [...some({ updateError: 'fatal' }), plugin('new')] })
    for (const test of ['plugin-update', 'plugin-update-all', 'plugin-remove', 'plugin-update-error']) {
      const shown = dialog().findAll(`[data-test=plugins-panel-installed] [data-test=${test}]`)
      expect(shown).toHaveLength(0)
    }
    expect(has('plugin-update-all')).toBe(false)
    expect(lines()).toHaveLength(2)
    await goTo('not-installed')
    expect(row('new').find('[data-test=plugin-install]').exists()).toBe(true)
    await goTo('installed')
    await choose(0)
    expect(lines()).toHaveLength(0)
    expect(has('plugin-update-all')).toBe(true)
    expect(row('jira').find('[data-test=plugin-remove]').exists()).toBe(true)
  })

  it.each([[null], ['locked']])('one that is being removed takes no setting: %s', async (why) => {
    await start(
      { plugins: [installed('jira', { agents: states('on', 'off', 'on'), removing: { error: why } })] },
      { set: { claude: { jira: false } } },
    )
    expect(kinds('jira')).toHaveLength(0)
    expect(useDefault('jira').exists()).toBe(false)
    expect(said('jira', 'plugin-being-removed')).toEqual(['This plugin is being removed.'])
  })
})

describe('what is wrong in a project', () => {
  const tip = () => dialog().find<HTMLElement>('[aria-label="Problems in this project"]')
  const problems = () => dialog().findAll('[data-test=project-problem]').map((one) => one.text())
  const HERE = 'Conversations from the Hub still use what you set here.'
  const OTHER = "The Hub couldn't write its settings file here. The reason is in logs/core.log."

  it.each([
    [
      'tracked',
      "Its settings file here is shared in Git, so the Hub doesn't change it. In the terminal, the team's settings are used.",
    ],
    [
      'untrusted',
      "It ignores this project's settings until you trust the folder in it. Until then, the terminal uses the settings for all projects.",
    ],
    [
      'link',
      "Its settings folder here is a link, so the Hub doesn't write to it. The terminal may use other settings.",
    ],
    [
      'unreadable',
      "The Hub can't read its settings file here, so it doesn't change it. The terminal may use other settings.",
    ],
    [
      'same_name',
      'It has another plugin with the same name, so the Hub leaves that one alone in the terminal.',
    ],
    ['busy', 'Its settings file here keeps changing. The Hub tries again in a minute.'],
    ['missing', "The project's folder is not there."],
    [
      'account_folder',
      "This folder holds its own settings for all projects, so the Hub doesn't write project settings here.",
    ],
    ['failed', OTHER],
    ['a newer one', OTHER],
  ])('%s', async (code, text) => {
    await start({}, { problems: { codex: [code] } })
    expect(problems()).toEqual([`Codex: ${text}`])
    expect(dialog().get('[data-test=project-problems]').text().endsWith(HERE)).toBe(true)
    // It does not open by itself.
    expect(tip().attributes('aria-expanded')).toBe('false')
  })

  it('of more than one kind of agent, in their order', async () => {
    await start({}, { problems: { codex: ['missing', 'busy'], claude: ['missing'], gone: ['busy'] } })
    expect(problems()).toEqual([
      "Claude Code: The project's folder is not there.",
      "Codex: The project's folder is not there.",
      'Codex: Its settings file here keeps changing. The Hub tries again in a minute.',
    ])
  })

  it('only of the project that is chosen', async () => {
    await start({ projects: [project(HUB), project(WEB, { problems: { codex: ['missing'] } })] })
    expect(tip().exists()).toBe(false)
    await choose(2)
    expect(tip().exists()).toBe(true)
    await choose(0)
    expect(tip().exists()).toBe(false)
  })

  it('as the core says when something is set, and once it is over', async () => {
    await start({}, { problems: { codex: ['busy'] } })
    answer(PUT, saved(true, 'untrusted'))
    await press('jira', 'claude')
    expect(problems()).toHaveLength(2)
    expect(problems()[0]).toContain('Claude Code: It ignores')
    expect(onOf('jira', 'claude')).toBe('on')
    answer(PUT, saved(true))
    await press('jira', 'codex')
    expect(problems()).toHaveLength(1)
    // The user trusted the folder, which the core found out by itself.
    await change(true, { projects: [project(HUB, { set: { claude: { jira: true } } })] })
    expect(tip().exists()).toBe(false)
  })
})

const ofProject = (id: string, key: string) =>
  `${outsideKey(id)}?project=${encodeURIComponent(key)}`
const own = (name: string, over: Partial<FoundPlugin> = {}) => found(name, { project: true, ...over })
const answers = (...plugins: FoundPlugin[]) => ({ status: 200, body: outside(...plugins) })

/** The last tab, on one project, where the first agent has `plugins`. */
async function startOutside(plugins: FoundPlugin[], over: Partial<Hub> = {}) {
  const agents = [agent('A1', { name: 'work' }), codex('A2', { name: 'cx' })]
  answer(ofProject('A1', HUB), answers(...plugins))
  answer(ofProject('A2', HUB), answers())
  answer(ofProject('A1', WEB), answers())
  answer(ofProject('A2', WEB), answers())
  await openPlugins({ agents, projects: [project(HUB), project(WEB)], ...over })
  await goTo('outside')
  await choose(1)
}

describe("a project's own plugins", () => {
  const names = () => outsideRows().map((one) => one.attributes('data-name'))

  it('are there with those the agent has everywhere, and say so', async () => {
    await startOutside([
      found('mine'),
      own('here'),
      own('off', { enabled: false }),
      own('from-nowhere', { marketplace: null }),
    ])
    expect(sent(ofProject('A1', HUB))).toHaveLength(1)
    expect(sent(ofProject('A2', HUB))).toHaveLength(1)
    expect(inOutside('mine', 'plugin-facts')).toEqual(['market-M1 · On'])
    expect(inOutside('here', 'plugin-facts')).toEqual(['market-M1 · On · Only this project'])
    expect(inOutside('off', 'plugin-facts')).toEqual(['market-M1 · Off · Only this project'])
    expect(inOutside('from-nowhere', 'plugin-facts')).toEqual([
      'Unknown marketplace · On · Only this project',
    ])
  })

  it('go at once with the project, and a late answer is dropped', async () => {
    await startOutside([found('mine'), own('here')], { outside: { A1: outside(found('mine')) } })
    expect(names()).toEqual(['mine', 'here'])
    const [web, again] = [later(), later()]
    answer(ofProject('A1', WEB), web.reply)
    answer(ofProject('A1', HUB), again.reply)
    await choose(2)
    expect(names()).toEqual(['mine'])
    await choose(1)
    web.give(answers(found('mine'), own('there')))
    await settle()
    expect(names()).toEqual(['mine'])
    again.give(answers(found('mine'), own('here')))
    await settle()
    expect(names()).toEqual(['mine', 'here'])
    await choose(0)
    expect(names()).toEqual(['mine'])
  })

  it.each([
    ['nothing else', []],
    ['one everywhere', [found('mine')]],
  ])('are not said to be missing while the agent is asked: %s', async (_, rest) => {
    await startOutside([...rest, own('here')], { outside: { A1: outside(...rest) } })
    await choose(0)
    expect(tabOf('outside').text()).toBe(`Outside (${rest.length})`)
    const slow = later()
    answer(ofProject('A1', HUB), slow.reply)
    await choose(1)
    expect(names()).toEqual(rest.map(({ name }) => name))
    expect(has('outside-none')).toBe(false)
    expect(textOf('outside-asking')).toBe('Asking work for its plugins…')
    expect([tabOf('outside').text(), agentTab('A1').text()]).toEqual(['Outside', 'work'])
    slow.give(answers(...rest, own('here')))
    await settle()
    expect(has('outside-asking')).toBe(false)
    expect(tabOf('outside').text()).toBe(`Outside (${rest.length + 1})`)
    // Of all projects everything is known already.
    answer(outsideKey('A1'), 'pending')
    await choose(0)
    expect(has('outside-asking')).toBe(false)
  })

  it('do not keep one from being installed for all projects', async () => {
    await startOutside([own('new')], { plugins: [plugin('new')] })
    await goTo('not-installed')
    expect(row('new').find('[data-test=plugin-install]').exists()).toBe(true)
    expect(inRow('new', 'plugin-own-copy')).toEqual([])
  })

  it('a setting of the project asks no agent again', async () => {
    await startOutside([], { plugins: [installed('jira')] })
    await goTo('installed')
    calls.length = 0
    answer(PUT, saved(false))
    await press('jira', 'claude')
    await change(true)
    expect(calls.filter(({ path }) => path.includes('/outside/'))).toEqual([])
  })

  it.each<[MoveBlocked | string, string]>([
    ['tracked', "It is set in a file the team shares in Git, so the Hub doesn't change it."],
    ['agent_folder', "It is a folder of this project (.agents/plugins), so the Hub doesn't change it."],
    ['own_copy', 'work has its own copy for all projects. Move that one to the Hub first.'],
    ['link', "This project's settings folder is a link, so the Hub doesn't write to it."],
    ['project_unreadable', "The Hub can't read this project's settings file."],
    ['busy', "This project's settings file keeps changing. Try again in a minute."],
    ['missing', "The project's folder is not there."],
    ['account_folder', "This folder holds work's own settings for all projects."],
    ['failed', "The Hub can't write this project's settings file."],
    ['not_offered', "market-M1 in the Hub doesn't have this plugin."],
    ['a newer one', "The Hub can't move this plugin."],
  ])("can't be moved: %s", async (blocked, why) => {
    await startOutside([own('jira', { blocked: blocked as MoveBlocked })])
    expect(inOutside('jira', 'plugin-why')).toEqual([why])
    expect(inOutside('jira', 'plugin-cant-move')).toEqual(["Can't move"])
  })
})

describe("moves a project's plugin", () => {
  const MOVE = 'POST /api/plugins/move'
  const mine = (over: Partial<FoundPlugin> = {}, how: Partial<OutsideMove> = {}) =>
    own('jira', { version: '1.12.1', move: move('jira', how), ...over })
  const text = () => inOutside('jira', 'plugin-move-text')
  const moving = () =>
    job({ kind: 'move', plugin: 'jira', marketplace: 'M1', project: HUB, step: 'moving' })

  it.each<[string, boolean, Partial<Hub>, string]>([
    [
      'on',
      true,
      {},
      'The Hub installs its own copy, turns it on only in this project, then removes yours.',
    ],
    ['off', false, {}, 'The Hub installs its own copy, turned off, then removes yours.'],
    [
      'on, and the Hub has it',
      true,
      { plugins: [installed('jira')] },
      'The Hub turns its copy on in this project, then removes yours.',
    ],
    [
      'off, and the Hub has it',
      false,
      { plugins: [installed('jira')] },
      'The Hub removes your copy. Its own stays as it is.',
    ],
    [
      'the Hub has one of another marketplace',
      true,
      { plugins: [installed('jira', { marketplace: 'M2' }), plugin('jira')] },
      'The Hub installs its own copy, turns it on only in this project, then removes yours.',
    ],
  ])('says what will be: %s', async (_, enabled, over, explained) => {
    await startOutside([mine({ enabled }, { others: ['A2'] })], over)
    await pressOutside('jira', 'plugin-move')
    expect(inOutside('jira', 'plugin-move-title')).toEqual(['Move "jira" to the Hub?'])
    expect(inOutside('jira', 'plugin-move-agent')).toEqual([
      'work: 1.12.1 → 1.13.0',
      'cx: installs 1.13.0, off',
    ])
    expect(inOutside('jira', 'plugin-move-note')).toEqual([])
    expect(text()).toEqual([explained])
    answer(MOVE, 'pending')
    await pressOutside('jira', 'plugin-confirm-move')
    expect(sent(MOVE).map((call) => JSON.parse(call.body!))).toEqual([
      { marketplace: 'M1', plugin: 'jira', agents: ['A1'], project: HUB },
    ])
  })

  it('says what is special', async () => {
    await startOutside([mine({}, { savedData: true, unchecked: true })])
    await pressOutside('jira', 'plugin-move')
    expect(inOutside('jira', 'plugin-move-note')).toEqual([
      "Data your copy saved stays on disk, but the Hub's copy starts without it.",
      "Not checked yet. The Hub downloads and checks it first, and moves nothing if it can't be installed.",
    ])
  })

  it('one the agent has everywhere: as without a project', async () => {
    await startOutside([mine({ project: false }, { others: ['A2'] })])
    await pressOutside('jira', 'plugin-move')
    expect(inOutside('jira', 'plugin-move-agent')[1]).toBe('cx: installs 1.13.0, on')
    expect(text()[0]).toContain('Settings a project has for your copy stop working.')
    answer(MOVE, 'pending')
    await pressOutside('jira', 'plugin-confirm-move')
    expect(sent(MOVE).map((call) => JSON.parse(call.body!))).toEqual([
      { marketplace: 'M1', plugin: 'jira', agents: ['A1'] },
    ])
  })

  it.each([
    ['a project has', mine(), 1],
    ['the agent has everywhere', mine({ project: false }), 0],
  ])('a refusal goes once the Hub changes the agent, for one %s', async (_, one, left) => {
    await startOutside([one])
    answer(MOVE, error(507, 'DISK_FULL', 'disk full'))
    await pressOutside('jira', 'plugin-move')
    await pressOutside('jira', 'plugin-confirm-move')
    expect(inOutside('jira', 'plugin-failure')).toEqual(['disk fullTry again'])
    const settling = job({ kind: 'settle', plugin: 'jira', marketplace: 'M1', agent: 'A1' })
    await change(false, { jobs: [settling] })
    expect(inOutside('jira', 'plugin-failure')).toHaveLength(left)
  })

  it('goes on only in the project it was asked for', async () => {
    await startOutside([mine()], { plugins: [installed('jira')] })
    answer(ofProject('A1', WEB), answers(mine()))
    answer(MOVE, accepted())
    hub.jobs = [moving()]
    answerHub()
    await pressOutside('jira', 'plugin-move')
    await pressOutside('jira', 'plugin-confirm-move')
    const button = () => outsideRow('jira').get('[data-test=plugin-move]')
    expect(button().text()).toBe('Moving…')
    await choose(2)
    expect(button().text()).toBe('Move to Hub')
    expect(isOff(button())).toBe(true)
  })
})

describe('a project move that failed', () => {
  const MOVE = 'POST /api/plugins/move'
  const mine = own('jira', { version: '1.12.1', move: move('jira') })
  const theirs = { ...mine, project: false }
  const why = (id: string, message: string) => ({ agent: id, message })
  const failure = (...failures: { agent: string; message: string }[]) =>
    failed('AGENTS_FAILED', 'no', {
      kind: 'move',
      plugin: 'jira',
      marketplace: 'M1',
      project: HUB,
      failures,
    })
  const inHub = installed('jira', { agents: states('off', 'off') })
  const said = () => dialog().findAll('[data-test=plugin-failure]')
  /** Every Try again there is, on every tab: none turns the plugin on. */
  async function pressEveryRetry() {
    for (const tab of ['installed', 'not-installed', 'outside'] as const) {
      await goTo(tab)
      for (const one of dialog().findAll('[data-test=plugin-try-again], [data-test=plugin-settle]')) {
        await one.trigger('click')
        await settle()
      }
    }
    expect(changes().filter(({ body }) => body?.includes('"on":true'))).toEqual([])
  }

  it('on the same page: said only in its project, where Try again moves it again', async () => {
    await startOutside([mine], { plugins: [inHub] })
    answer(ofProject('A1', WEB), answers(mine))
    answer(MOVE, accepted())
    hub.jobs = [{ ...failure(), state: 'running', step: 'moving', error: null }]
    answerHub()
    await pressOutside('jira', 'plugin-move')
    await pressOutside('jira', 'plugin-confirm-move')
    await change(true, { jobs: [failure(why('A1', 'locked'))] })
    expect(inOutside('jira', 'plugin-failure')).toEqual(["Couldn't move it in work: lockedTry again"])
    await choose(2)
    expect(said()).toHaveLength(0)
    await choose(0)
    expect(said()).toHaveLength(0)
    await pressEveryRetry()
    expect(sent(MOVE)).toHaveLength(1)
    await choose(1)
    answer(MOVE, 'pending')
    await pressEveryRetry()
    expect(sent(MOVE).map((call) => JSON.parse(call.body!))).toEqual(
      Array(2).fill({ marketplace: 'M1', plugin: 'jira', agents: ['A1'], project: HUB }),
    )
  })

  it.each([
    ['in the agent', failure(why('A1', 'locked')), "Couldn't move it in work: locked"],
    ['before any agent', failure(), 'no'],
  ])('on a page opened later, or asked for on another one: %s', async (_, job, text) => {
    // The agent has one for all projects too, which that move was not about.
    await startOutside([mine], { plugins: [inHub], jobs: [job], outside: { A1: outside(theirs) } })
    answer(ofProject('A1', WEB), answers(mine))
    expect(inOutside('jira', 'plugin-failure')).toEqual([`${text}Try again`])
    await choose(2)
    expect(said()).toHaveLength(0)
    await choose(0)
    expect(outsideRows()).toHaveLength(1)
    expect(said()).toHaveLength(0)
    await pressEveryRetry()
    expect(changes()).toEqual([])
    await choose(1)
    answer(MOVE, 'pending')
    await pressEveryRetry()
    expect(changes().map((call) => JSON.parse(call.body!))).toEqual([
      { marketplace: 'M1', plugin: 'jira', agents: ['A1'], project: HUB },
    ])
  })

  it('in another agent, which only gets it: settles it there, off', async () => {
    const left = installed('jira', {
      agents: [
        { id: 'A1', state: 'off', pending: null },
        { id: 'A2', state: 'off', pending: { error: 'locked' } },
      ],
    })
    await openPlugins({
      agents: [agent('A1', { name: 'work' }), codex('A2', { name: 'cx' })],
      projects: [project(HUB)],
      plugins: [left],
      jobs: [failure(why('A2', 'locked'))],
    })
    expect(said()).toHaveLength(0)
    expect(inRow('jira', 'plugin-left-why')).toEqual(['cx: locked'])
    const SETTLE = 'POST /api/plugins/installed/jira/agents/A2/settle'
    answer(SETTLE, 'pending')
    await pressEveryRetry()
    expect(changes().map(({ method, path }) => `${method} ${path}`)).toEqual([SETTLE])
  })

  it('a move of an older Hub, which names no project, is one for all of them', async () => {
    const { project: _, ...job } = failure(why('A1', 'locked'))
    await startOutside([mine], { jobs: [job], outside: { A1: outside(theirs) } })
    expect(said()).toHaveLength(0)
    await choose(0)
    expect(inOutside('jira', 'plugin-failure')).toEqual(["Couldn't move it in work: lockedTry again"])
  })
})
