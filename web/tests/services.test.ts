import { afterEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import { lockNow, markUnlocked, resetLock } from '../src/lock'
import type { HubAgent, PluginProject } from '../src/plugins'
import {
  type Account,
  browser,
  resetServices,
  type Service,
  type ServiceSwitches,
  type ServiceTool,
} from '../src/services'
import { resetSession, session } from '../src/session'
import { closeDialog, openSettings, ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  later,
  lastSocket,
  open,
  router,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { agent, machine, remote } from './plugins-helpers'

useFakeCore()
afterEach(() => vi.restoreAllMocks())

const ok = (body: unknown) => ({ status: 200, body })
const CANT_REACH = "Can't reach the Hub. Check that it is running, then try again."

const tool = (name: string, over: Partial<ServiceTool> = {}): ServiceTool => ({
  name,
  title: null,
  description: `What ${name} does`,
  readOnly: false,
  setting: 'allow',
  unusable: null,
  ...over,
})
const ID = '4f0c'
const OFF: Account = {
  id: ID,
  name: 'main',
  about: '',
  startsOn: true,
  app: null,
  state: 'off',
  problem: null,
  signedInAs: null,
  sites: [],
  listedAt: null,
  listProblem: null,
  tools: [],
  switches: {},
}
const connected = (over: Partial<Account> = {}): Account => ({
  ...OFF,
  state: 'connected',
  signedInAs: 'me@example.com',
  sites: ['example.atlassian.net', 'other.atlassian.net'],
  listedAt: Math.floor(Date.now() / 1000) - 5 * 60,
  tools: [
    tool('addComment', { title: 'Add a comment' }),
    tool('getIssue', { title: 'Get an issue', readOnly: true }),
    tool('search', { readOnly: true }),
    tool('editIssue'),
  ],
  ...over,
})
const jira = (account: Account, signInHint: string | null = null): Service => ({
  id: 'jira',
  name: 'Jira',
  about: 'Read and change Jira issues',
  signInHint,
  canAdd: true,
  accounts: [account],
})
const list = (...accounts: Account[]) => ok({ services: accounts.map((one) => jira(one)) })

let seq = 0
async function send(type: string, data: unknown = {}, machine = 'local') {
  lastSocket().serverSend({ machine, seq: ++seq, type, session: null, data })
  await settle()
}
const BOX = 'M1'
async function start(...answers: Parameters<typeof answer>[1][]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/services', ...answers)
  await open('/')
  await hello()
  calls.length = 0
}
async function hello() {
  seq = 0
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: { [BOX]: 'R1' } },
  })
  await settle()
}
const byTest = (test: string) => wrapper.find(`[data-test=${test}]`)
const has = (test: string) => byTest(test).exists()
const press = async (test: string) => {
  await wrapper.get(`[data-test=${test}]`).trigger('click')
  await settle()
}
async function show(...answers: Parameters<typeof answer>[1][]) {
  await start(...answers)
  await press('settings')
  await press('settings-nav-services')
}
async function showTools(...answers: Parameters<typeof answer>[1][]) {
  await show(...answers)
  await press('service-tools-button')
}
const sent = (method: string, path: string) =>
  calls.filter((c) => c.method === method && c.path === path)
const reads = () => sent('GET', '/api/services').length
const refreshes = () => sent('POST', '/api/services/refresh').length
const card = () => wrapper.get('[data-test=service-jira]')
const cardButton = () => card().get('[data-test=service-button]')
async function pick(picker: string, name: string) {
  await byTest(picker).get('button').trigger('click')
  await settle()
  const option = byTest(picker)
    .findAll('[role=option]')
    .find((one) => one.text().startsWith(name))
  await option!.trigger('mousedown')
  await settle()
}
const toolNames = (group: string) =>
  card()
    .findAll(`[data-test=service-tools-${group}] [data-test=tool-name]`)
    .map((t) => t.text())

describe('the page', () => {
  it('is always listed, and says why it could not be read', async () => {
    const parts = () => wrapper.findAll('nav[aria-label=Settings] button').map((b) => b.text())
    const all = [
      'This device',
      'Agents',
      'System prompt',
      'Plugins',
      'Services',
      'Variables',
      'Machines',
      'Devices',
    ]
    await start(list())
    openSettings('agents')
    await settle()
    expect(parts()).toEqual(all)
    expect(reads()).toBe(0)

    for (const failure of [error(500, 'INTERNAL', 'No.'), 'network-error'] as const) {
      closeDialog()
      await settle()
      answer('GET /api/services', failure)
      openSettings('services')
      await settle()
      expect(parts()).toEqual(all)
      expect(ui.section).toBe('services')
      expect(byTest('services-failed').text()).toBe(`Couldn't load services: ${CANT_REACH}`)
      expect(has('unreachable')).toBe(false)
    }
  })

  it('says that it is being read', async () => {
    const reading = later()
    await start(reading.reply)
    openSettings('services')
    await settle()
    expect(byTest('services').text()).toContain('Loading services…')
    reading.give(error(500, 'INTERNAL', 'No.'))
    await settle()
    expect(byTest('services').text()).toContain(`Couldn't load services: ${CANT_REACH}`)
    expect(has('unreachable')).toBe(false)
  })

  it('a service that is not connected', async () => {
    await show(list(OFF))
    const parts = wrapper.findAll('nav[aria-label=Settings] button').map((b) => b.text())
    expect(parts.slice(parts.indexOf('Plugins'))).toEqual([
      'Plugins',
      'Services',
      'Variables',
      'Machines',
      'Devices',
    ])
    expect(byTest('settings-heading').text()).toBe('Services')
    expect(card().text()).toBe('JiraRead and change Jira issuesConnect')
  })

  it('opening it asks for the newest tools', async () => {
    await start(list(connected()))
    await press('settings')
    expect([reads(), refreshes()]).toEqual([0, 0])
    await press('settings-nav-services')
    expect([reads(), refreshes()]).toEqual([1, 1])
    await press('settings-nav-agents')
    await press('settings-nav-services')
    expect([reads(), refreshes()]).toEqual([2, 2])
  })

  it('a connected service', async () => {
    const html = '<b>bold</b> **not markdown**'
    const tools = connected().tools
    tools[0]!.description = html
    await showTools(list(connected({ tools })))
    expect(card().text()).toContain('Connected')
    expect(byTest('service-account').text()).toBe('Signed in as me@example.com')
    expect(byTest('service-sites').text()).toBe('Access to example.atlassian.net, other.atlassian.net')
    expect(cardButton().text()).toBe('Disconnect')
    expect(card().findAll('h5').map((h) => h.text())).toEqual(['Read', 'Write'])
    expect(toolNames('read')).toEqual(['Get an issue', 'search'])
    expect(toolNames('write')).toEqual(['Add a comment', 'editIssue'])
    const description = card().get('[data-test=service-tools-write] [data-test=tool-description]')
    expect(description.text()).toBe(html)
    expect(description.element.children).toHaveLength(0)
  })

  it('what a tool does is behind its "i"', async () => {
    const tools = [tool('search', { readOnly: true }), tool('getIssue', { description: '' })]
    await showTools(list(connected({ tools })))
    const [search, getIssue] = card().findAll('[data-test=service-tool]')
    expect(search!.get('[data-test=info-tip]').attributes('aria-label')).toBe('About search')
    const panel = search!.get('[data-test=info-panel]')
    expect(panel.get('[data-test=tool-description]').text()).toBe('What search does')
    expect(getIssue!.find('[data-test=info-tip]').exists()).toBe(false)
  })

  it('a sign-in that no longer works', async () => {
    const problem = 'Jira says this sign-in is no longer valid.'
    await showTools(list(connected({ state: 'signInAgain', problem })))
    expect(byTest('service-problem').text()).toBe(problem)
    expect(has('service-state')).toBe(false)
    expect(cardButton().text()).toBe('Sign in again')
    expect(toolNames('read')).toHaveLength(2)
  })

  it('a list that could not be updated', async () => {
    const listProblem = 'Jira did not answer.'
    await showTools(list(connected({ listProblem })))
    expect(byTest('service-list-problem').text()).toBe(
      "Couldn't update the tools: Jira did not answer. These are from 5m ago.",
    )
    expect(toolNames('write')).toHaveLength(2)

    answer('GET /api/services', list(connected({ listProblem, listedAt: null, tools: [] })))
    await send('services.changed')
    expect(byTest('service-list-problem').text()).toBe(
      "Couldn't update the tools: Jira did not answer.",
    )
  })

  it('a tool no agent can use', async () => {
    const tools = [
      tool('bad name', { unusable: 'badName' }),
      tool('same', { unusable: 'sameName' }),
      tool('fine'),
    ]
    await showTools(list(connected({ tools })))
    const rows = card().findAll('[data-test=service-tool]')
    expect(rows[0]!.get('[data-test=tool-unusable]').text()).toBe(
      "Agents can't use this tool: its name is too long or has characters they don't take.",
    )
    expect(rows[1]!.get('[data-test=tool-unusable]').text()).toBe(
      "Agents can't use this tool: another one has the same name.",
    )
    expect(rows[2]!.find('[data-test=tool-unusable]').exists()).toBe(false)
  })

  it('follows the changes', async () => {
    await show(list(OFF))
    answer('GET /api/services', list(connected()))
    await send('services.changed', {}, BOX)
    expect(reads()).toBe(1)
    await send('services.changed')
    expect(reads()).toBe(2)
    expect(cardButton().text()).toBe('Disconnect')

    answer('GET /api/services', list(OFF))
    await send('resync')
    expect(reads()).toBe(3)
    expect(cardButton().text()).toBe('Connect')

    closeDialog()
    await settle()
    await send('services.changed')
    expect(reads()).toBe(3)
  })

  it('an answer that comes late does not take the place of a newer one', async () => {
    const old = later()
    await show(list(OFF))
    answer('GET /api/services', old.reply, list(connected()))
    await send('services.changed')
    await send('services.changed')
    old.give(list(OFF))
    await settle()
    expect(cardButton().text()).toBe('Disconnect')
  })

  it('says what it covers', async () => {
    await show(list(OFF))
    expect(byTest('services-notes').findAll('p').map((p) => p.text())).toEqual([
      'New tools reach a conversation when you start it, resume it or type /reload in it. Turning a tool off works at once.',
      'This only covers the tools the Hub gives your agents. Programs on your computer, such as jira-cli, are not affected.',
      'Turn a service on or off for each agent here, for all projects or for one. The settings of its tools are the same everywhere.',
    ])
    const tips = byTest('services').findAll('[data-test=info-tip]')
    expect(tips.map((tip) => tip.attributes('aria-label'))).toEqual(['About services', 'About Jira'])
    const panel = card().get('[data-test=info-panel]')
    expect(panel.text()).toBe('Read and change Jira issues')
  })
})

describe('the list of the tools', () => {
  const toolsButton = () => card().get<HTMLElement>('[data-test=service-tools-button]')
  const isOpen = () => toolsButton().attributes('aria-expanded')
  const groups = () => card().findAll('h5').map((h) => h.text())

  it('the tools show when asked for', async () => {
    await show(list(connected()))
    expect(toolsButton().text()).toBe('Tools (4)')
    expect(isOpen()).toBe('false')
    expect(has('service-tool')).toBe(false)
    await press('service-tools-button')
    expect(isOpen()).toBe('true')
    expect(groups()).toEqual(['Read', 'Write'])
    await press('service-tools-button')
    expect(isOpen()).toBe('false')
    expect(groups()).toEqual([])
  })

  it('an update does not open or close the tools', async () => {
    const withMore = (n: number) => {
      const service = connected()
      for (let i = 0; i < n; i++) service.tools.push(tool(`more${i}`))
      return list(service)
    }
    await show(list(connected()))
    answer('GET /api/services', withMore(1))
    await send('services.changed')
    expect([toolsButton().text(), isOpen()]).toEqual(['Tools (5)', 'false'])

    await press('service-tools-button')
    toolsButton().element.focus()
    const focused = document.activeElement
    answer('GET /api/services', withMore(2))
    await send('services.changed')
    expect([toolsButton().text(), isOpen()]).toEqual(['Tools (6)', 'true'])
    expect(toolNames('write')).toContain('more1')
    expect(document.activeElement).toBe(focused)
    expect(focused).toBe(toolsButton().element)
  })

  it('without tools there is no button', async () => {
    await show(list(OFF))
    expect(has('service-tools-button')).toBe(false)
    const listProblem = 'Jira did not answer.'
    answer('GET /api/services', list(connected({ tools: [], listedAt: null, listProblem })))
    await send('services.changed')
    expect(has('service-tools-button')).toBe(false)
    expect(byTest('service-list-problem').text()).toBe(
      "Couldn't update the tools: Jira did not answer.",
    )
    answer('GET /api/services', list(connected({ listProblem })))
    await send('services.changed')
    expect(isOpen()).toBe('false')
    expect(has('service-list-problem')).toBe(true)
  })
})

describe('what agents may do with a tool', () => {
  const TOOLS = `/api/services/accounts/${ID}/tools`
  const PUT = `PUT ${TOOLS}`
  const sets = () => sent('PUT', TOOLS).map((c) => JSON.parse(c.body!))
  const group = (name: string) => card().get(`[role=group][aria-label="${name}"]`)
  const pressed = (name: string) =>
    group(name)
      .findAll('button[aria-pressed=true]')
      .map((b) => b.text())
  async function choose(name: string, setting: string) {
    await group(name)
      .findAll('button')
      .find((b) => b.text() === setting)!
      .trigger('click')
    await settle()
  }
  const withSettings = (settings: Record<string, ServiceTool['setting']>) => {
    const service = connected()
    for (const t of service.tools) t.setting = settings[t.name] ?? 'allow'
    return service
  }

  it('changing one tool', async () => {
    await showTools(list(connected()))
    expect(group('search').findAll('button').map((b) => b.text())).toEqual([
      'Off',
      'Ask first',
      'Allow',
    ])
    const saving = later()
    answer(PUT, saving.reply)
    await choose('Add a comment', 'Ask first')
    expect(pressed('Add a comment')).toEqual(['Ask first'])
    expect(sets()).toEqual([{ set: { addComment: 'ask' } }])

    saving.give(ok({ ...withSettings({ addComment: 'ask' }), signedInAs: 'you@example.com' }))
    await settle()
    expect(pressed('Add a comment')).toEqual(['Ask first'])
    expect(byTest('service-account').text()).toBe('Signed in as you@example.com')
    expect(reads()).toBe(1)

    await choose('Add a comment', 'Ask first')
    expect(sets()).toHaveLength(1)
  })

  it('changing a whole group', async () => {
    await showTools(list(withSettings({ search: 'off' })))
    expect(pressed('All read tools')).toEqual([])
    expect(pressed('All write tools')).toEqual(['Allow'])
    answer(PUT, ok(withSettings({ search: 'ask', getIssue: 'ask' })))
    await choose('All read tools', 'Ask first')
    expect(sets()).toEqual([{ set: { getIssue: 'ask', search: 'ask' } }])
    expect(pressed('All read tools')).toEqual(['Ask first'])
    expect([pressed('Get an issue'), pressed('search')]).toEqual([['Ask first'], ['Ask first']])
    expect(pressed('All write tools')).toEqual(['Allow'])
  })

  it('a change that fails', async () => {
    await showTools(list(connected()))
    answer(PUT, error(400, 'BAD_REQUEST', 'Jira has no tool "search".'))
    await choose('search', 'Off')
    expect(pressed('search')).toEqual(['Allow'])
    expect(byTest('service-error').text()).toBe('Jira has no tool "search".')

    answer(PUT, 'pending')
    vi.useFakeTimers()
    try {
      await group('search').get('[data-test=tool-off]').trigger('click')
      expect(pressed('search')).toEqual(['Off'])
      expect(has('service-error')).toBe(false)
      await vi.advanceTimersByTimeAsync(10_000)
    } finally {
      vi.useRealTimers()
    }
    await settle()
    expect(pressed('search')).toEqual(['Allow'])
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(has('unreachable')).toBe(false)

    answer(PUT, error(500, 'INTERNAL', 'The Hub could not save it.'))
    await choose('search', 'Off')
    expect(byTest('service-error').text()).toBe('The Hub could not save it.')
    expect(has('unreachable')).toBe(false)
  })

  it('a change under way is not undone', async () => {
    await showTools(list(connected()))
    const [first, second] = [later(), later()]
    answer(PUT, first.reply, second.reply)
    await choose('search', 'Off')
    await send('services.changed')
    expect(reads()).toBe(2)
    expect(pressed('search')).toEqual(['Off'])

    await choose('search', 'Ask first')
    expect(sets()).toEqual([{ set: { search: 'off' } }])
    first.give(ok(withSettings({ search: 'off' })))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
    expect(sets()).toEqual([{ set: { search: 'off' } }, { set: { search: 'ask' } }])
    second.give(ok(withSettings({ search: 'ask' })))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
  })

  it('a failure of a choice made again since is not told', async () => {
    await showTools(list(connected()))
    const first = later()
    answer(PUT, first.reply, ok(withSettings({ search: 'ask' })))
    await choose('search', 'Off')
    await choose('search', 'Ask first')
    first.give(error(500, 'INTERNAL', 'The Hub could not save it.'))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
    expect(has('service-error')).toBe(false)
  })

  it('an old reading does not undo a change, nor its answer a newer reading', async () => {
    await showTools(list(connected()))
    const [reading, saving] = [later(), later()]
    answer('GET /api/services', reading.reply)
    await send('services.changed')
    answer(PUT, saving.reply)
    await choose('search', 'Off')
    saving.give(ok(withSettings({ search: 'off' })))
    await settle()
    reading.give(list(connected()))
    await settle()
    expect(pressed('search')).toEqual(['Off'])

    const late = later()
    answer(PUT, late.reply)
    await choose('search', 'Ask first')
    const newer = withSettings({ search: 'ask' })
    newer.tools.push(tool('brandNew'))
    answer('GET /api/services', list(newer))
    await send('services.changed')
    late.give(ok(withSettings({ search: 'ask' })))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
    expect(toolNames('write')).toContain('brandNew')
  })

  it('an update leaves the rows alone', async () => {
    await showTools(list(connected()))
    const rows = () => card().findAll('[data-test=service-tool]').map((r) => r.element)
    const before = rows()
    const button = group('search').get('[data-test=tool-ask]').element as HTMLElement
    button.focus()
    const more = connected()
    more.tools.unshift(tool('aFirst', { readOnly: true }))
    answer('GET /api/services', list(more))
    await send('services.changed')
    expect(toolNames('read')).toEqual(['aFirst', 'Get an issue', 'search'])
    expect(rows().filter((r) => !before.includes(r))).toHaveLength(1)
    expect(rows()).toEqual(expect.arrayContaining(before))
    expect(document.activeElement).toBe(button)
  })
})

describe('for which agents a service is on', () => {
  const SWITCHES = `/api/services/accounts/${ID}/switches`
  const PUT = `PUT ${SWITCHES}`
  const HUB = '/api/plugins/hub'
  const AGENTS = [
    agent('A1', { name: 'work' }),
    agent('A2', { name: 'cx', kind: 'codex', kindName: 'Codex', available: false }),
    agent('A3', { name: 'home' }),
  ]
  const WEB = 'd:\\work\\web\\.git'
  const API = 'd:\\work\\api\\.git'
  const project = (key: string, name: string): PluginProject => ({
    key,
    name,
    root: `<b>${name}</b>`,
    set: {},
    problems: {},
  })
  const PROJECTS = [project(WEB, 'web'), project(API, 'api')]
  const hub = (agents: HubAgent[] = AGENTS, projects = PROJECTS) =>
    ok({ git: true, agents, marketplaces: [], plugins: [], projects, jobs: [] })
  const hubReads = (m = 'local') =>
    sent('GET', m === 'local' ? HUB : `${remote(m)}/plugins/hub`).length

  const switched = (over: Partial<ServiceSwitches>, rest: Partial<Account> = {}) =>
    connected({ switches: { local: { agents: {}, projects: {}, ...over } }, ...rest })
  const inWeb = (kinds: Record<string, boolean>) => switched({ projects: { [WEB]: kinds } })

  async function showHub(service: Account, answers = [hub()], signInHint: string | null = null) {
    answer(`GET ${HUB}`, ...answers)
    await show(ok({ services: [jira(service, signInHint)] }))
  }
  async function showMachines(service: Account, ...machines: MachineView[]) {
    answer('GET /api/machines', ok({ machines, configHosts: [] }))
    for (const { id } of machines) {
      answer(`GET ${remote(id)}/sessions`, ok({ sessions: [], seq: 0, run: `R-${id}` }))
      answer(`GET ${remote(id)}/agents`, ok({ agents: [] }))
      answer(`GET ${remote(id)}/quotas`, ok({ seq: 0, quotas: [] }))
      const theirs = [agent('B1', { name: `on-${id}` })]
      answer(`GET ${remote(id)}/plugins/hub`, hub(theirs, [project(API, 'theirs')]))
    }
    await showHub(service)
  }

  const optionsOf = (picker: string) =>
    byTest(picker)
      .findAll('[role=option]')
      .map((one) => one.text())
  const chips = () => card().findAll('[role=switch], [data-test=service-kind] button')
  const chip = (name: string) => chips().find((one) => one.text() === name)!
  const isOn = (name: string) => {
    const mark = chip(name).find('[data-test=chip-check], [data-test=chip-unknown]')
    if (!mark.exists()) return false
    return mark.attributes('data-test') === 'chip-check' ? true : null
  }
  const shown = () => Object.fromEntries(chips().map((one) => [one.text(), isOn(one.text())]))
  async function pressChip(name: string) {
    await chip(name).trigger('click')
    await settle()
  }
  const puts = () => sent('PUT', SWITCHES).map((c) => JSON.parse(c.body!))
  const set = () => card().find('[data-test=service-set]')

  it('the machine picker', async () => {
    await showHub(connected())
    expect(has('services-machine')).toBe(false)
    expect(Object.keys(shown())).toEqual(['work', 'cx', 'home'])
    expect(calls.filter((c) => c.path.startsWith('/api/plugins')).map((c) => c.path)).toEqual([HUB])
    leave()

    const service = connected({ switches: { [BOX]: { agents: { B1: false }, projects: {} } } })
    await showMachines(service, machine(BOX))
    expect(hubReads(BOX)).toBe(0)
    await press('service-tools-button')
    const theirs = later()
    answer(`GET ${remote(BOX)}/plugins/hub`, theirs.reply)
    await pick('services-machine', `box-${BOX}`)
    expect(shown()).toEqual({})
    expect(has('services-project')).toBe(false)
    theirs.give(hub([agent('B1', { name: 'theirs' })], [project(API, 'there')]))
    await settle()
    expect(shown()).toEqual({ theirs: false })
    expect(optionsOf('services-project')).toEqual(['All projects', 'there<b>there</b>'])
    expect(toolNames('read')).toHaveLength(2)

    answer(PUT, ok(connected()))
    await pressChip('theirs')
    expect(puts()).toEqual([{ machine: BOX, agent: 'B1', on: true }])
    expect(reads()).toBe(1)

    await send('plugins.changed', { done: true })
    expect(hubReads(BOX)).toBe(1)
    await send('plugins.changed', { done: true }, BOX)
    expect(hubReads(BOX)).toBe(2)
    await pick('services-machine', 'This')
    expect(Object.keys(shown())).toEqual(['work', 'cx', 'home'])
  })

  it('is read again when it may have changed', async () => {
    await showHub(connected())
    expect(hubReads()).toBe(1)
    const reading = later()
    answer(`GET ${HUB}`, reading.reply)
    await send('plugins.changed', { done: false })
    expect(hubReads()).toBe(2)
    expect(Object.keys(shown())).toHaveLength(3)
    reading.give(hub([agent('A9', { name: 'new' })]))
    await settle()
    expect(shown()).toEqual({ new: true })
    answer(`GET ${HUB}`, error(500, 'INTERNAL', 'No.'))
    await send('resync')
    expect(hubReads()).toBe(3)
    expect(shown()).toEqual({ new: true })
    expect(has('services-agents-error')).toBe(false)

    await press('settings-nav-agents')
    const before = hubReads()
    await send('plugins.changed', { done: true })
    expect(hubReads()).toBe(before)
  })

  it('a switch for each agent', async () => {
    await showHub(switched({ agents: { A3: false } }))
    expect(shown()).toEqual({ work: true, cx: true, home: false })
    expect(card().get('[data-test=service-agents]').attributes('aria-label')).toBe(
      'Agents that can use Jira',
    )
    const saving = later()
    answer(PUT, saving.reply)
    await pressChip('cx')
    expect(puts()).toEqual([{ machine: 'local', agent: 'A2', on: false }])
    expect(shown()).toEqual({ work: true, cx: false, home: false })
    saving.give(ok(switched({ agents: { A2: false, A3: false } })))
    await settle()
    expect(shown()).toEqual({ work: true, cx: false, home: false })

    answer(PUT, ok(switched({ agents: { A2: false } })))
    await pressChip('home')
    expect(puts().at(-1)).toEqual({ machine: 'local', agent: 'A3', on: true })
    expect(shown()).toEqual({ work: true, cx: false, home: true })
  })

  it('a switch for each kind in a project', async () => {
    const service = switched({ agents: { A3: false }, projects: { [API]: { codex: false } } })
    await showHub(service)
    await press('service-tools-button')
    await pick('services-project', 'web')
    expect(shown()).toEqual({ 'Claude Code': null, Codex: true })
    const why = 'Without a setting here: work is on, home is off.'
    expect(card().findAll('[data-test=service-kind-hint]').map((one) => one.text())).toEqual([why])
    expect(chip('Claude Code').attributes('aria-label')).toBe(`Claude Code: ${why}`)
    for (const test of ['service-button', 'service-tools-button', 'service-tool']) {
      expect(has(test)).toBe(false)
    }
    expect(set().exists()).toBe(false)

    answer(PUT, ok(inWeb({ claude: true })), ok(inWeb({ claude: true, codex: false })))
    await pressChip('Claude Code')
    await pressChip('Codex')
    expect(puts()).toEqual([
      { machine: 'local', project: WEB, kind: 'claude', on: true },
      { machine: 'local', project: WEB, kind: 'codex', on: false },
    ])
    expect(shown()).toEqual({ 'Claude Code': true, Codex: false })
    expect(set().text()).toBe('Set for this project: Claude Code, Codex')
    expect(chip('Codex').attributes('aria-label')).toBe('Codex, set for this project')

    answer(PUT, ok(inWeb({ codex: false })), ok(connected()))
    await press('service-use-default')
    expect(puts().slice(2)).toEqual([
      { machine: 'local', project: WEB, kind: 'claude', on: null },
      { machine: 'local', project: WEB, kind: 'codex', on: null },
    ])
    expect(shown()).toEqual({ 'Claude Code': true, Codex: true })
    expect(set().exists()).toBe(false)

    await pick('services-project', 'All projects')
    expect(toolNames('read')).toHaveLength(2)
  })

  const PLACES = [
    { place: 'All projects', name: 'cx', off: switched({ agents: { A2: false } }) },
    { place: 'web', name: 'Codex', off: inWeb({ codex: false }) },
  ]
  async function showAt(place: string) {
    await showHub(connected())
    if (place !== 'All projects') await pick('services-project', place)
  }

  it.each(PLACES)('a switch that fails: $place', async ({ place, name }) => {
    await showAt(place)
    answer(PUT, error(400, 'BAD_REQUEST', 'No.'))
    await pressChip(name)
    expect(isOn(name)).toBe(true)
    expect(byTest('service-error').text()).toBe("Couldn't save: No.")

    answer(PUT, 'pending')
    await after(10_000, async () => {
      await chip(name).trigger('click')
      expect(isOn(name)).toBe(false)
      expect(has('service-error')).toBe(false)
    })
    expect(isOn(name)).toBe(true)
    expect(byTest('service-error').text()).toBe(`Couldn't save: ${CANT_REACH}`)
    expect(has('unreachable')).toBe(false)

    await pick('services-project', 'api')
    expect(has('service-error')).toBe(false)
    await pick('services-project', place)
    expect(has('service-error')).toBe(true)
  })

  it.each(PLACES)('a switch under way is not undone: $place', async ({ place, name, off }) => {
    await showAt(place)
    const [first, second] = [later(), later()]
    answer(PUT, first.reply, second.reply)
    await pressChip(name)
    await send('services.changed')
    expect(reads()).toBe(2)
    expect(isOn(name)).toBe(false)

    await pressChip(name)
    expect(puts().map(({ on }) => on)).toEqual([false])
    first.give(ok(off))
    await settle()
    expect(isOn(name)).toBe(true)
    expect(puts().map(({ on }) => on)).toEqual([false, true])
    second.give(ok(connected()))
    await settle()
    expect(isOn(name)).toBe(true)
  })

  it.each(PLACES)('an answer that comes after a newer reading: $place', async (one) => {
    const { place, name, off } = one
    await showAt(place)
    const saving = later()
    answer(PUT, saving.reply)
    await pressChip(name)
    answer('GET /api/services', list(connected({ signedInAs: 'you@example.com' })))
    await send('services.changed')
    saving.give(ok(off))
    await settle()
    expect(isOn(name)).toBe(false)
    expect(byTest('service-account').text()).toBe('Signed in as you@example.com')
  })

  it('a machine that cannot be asked', async () => {
    const machines = [
      machine('off', { state: 'offline' }),
      machine('old', { features: ['plugins', 'plugin-settings', 'plugin-auto-update', 'service-tools'] }),
      machine('new', { compatible: false, remoteVersion: '0.9.0' }),
      machine('bad'),
    ]
    await showMachines(connected(), ...machines)
    const update = (name: string) =>
      `Update the Hub on ${name} to choose which of its agents can use the services.`
    for (const [id, said] of [
      ['off', 'box-off is offline. Connect it to choose which of its agents can use the services.'],
      ['old', update('box-old')],
      ['new', "Version doesn't match: this Hub 0.8.0, the machine 0.9.0"],
    ] as const) {
      await pick('services-machine', `box-${id}`)
      expect(byTest('services-notice').text()).toBe(said)
      expect(shown()).toEqual({})
      expect(hubReads(id)).toBe(0)
      expect(cardButton().text()).toBe('Disconnect')
    }

    answer(`GET ${remote('bad')}/plugins/hub`, error(500, 'INTERNAL', 'No.'))
    await pick('services-machine', 'box-bad')
    expect(has('services-notice')).toBe(false)
    expect(byTest('services-agents-error').text()).toBe("Couldn't load the agents of box-bad: No.")
    expect(shown()).toEqual({})
    await press('service-tools-button')
    expect(toolNames('read')).toHaveLength(2)
    answer(`GET ${remote('bad')}/plugins/hub`, hub())
    await press('services-agents-retry')
    expect(has('services-agents-error')).toBe(false)
    expect(Object.keys(shown())).toHaveLength(3)
    expect(toolNames('read')).toHaveLength(2)
  })

  it('switches of a service', async () => {
    const problem = 'Jira says this sign-in is no longer valid.'
    await showHub(OFF)
    expect(shown()).toEqual({})
    expect(has('service-not-connected')).toBe(false)
    await pick('services-project', 'web')
    expect(shown()).toEqual({})
    expect(byTest('service-not-connected').text()).toBe(
      'Not connected. Choose All projects to connect it.',
    )

    answer('GET /api/services', list(connected({ state: 'signInAgain', problem })))
    await send('services.changed')
    expect(has('service-not-connected')).toBe(false)
    expect(shown()).toEqual({ 'Claude Code': true, Codex: true })
    expect(byTest('service-problem').text()).toBe(
      `${problem} Choose All projects to sign in again.`,
    )
    await pick('services-project', 'All projects')
    expect(byTest('service-problem').text()).toBe(problem)
    expect(Object.keys(shown())).toHaveLength(3)
  })

  it('what to know before signing in', async () => {
    const signInHint = 'Choose <b>one</b> workspace.'
    const hint = () => card().find('[data-test=service-sign-in-hint]')
    const signInAgain = connected({ state: 'signInAgain', problem: 'It has ended.' })
    for (const service of [OFF, signInAgain]) {
      await showHub(service)
      expect(hint().exists()).toBe(false)
      leave()

      await showHub(service, [hub()], signInHint)
      expect(hint().text()).toBe(signInHint)
      const row = cardButton().element.closest('.grid')!
      expect(row.nextElementSibling).toBe(hint().element)
      await pick('services-project', 'web')
      expect(hint().exists()).toBe(false)
      leave()
    }

    await showHub(connected(), [hub()], signInHint)
    expect(byTest('service-state').text()).toBe('Connected')
    expect(hint().exists()).toBe(false)
  })

  it('without projects', async () => {
    await showHub(connected(), [hub(AGENTS, [])])
    expect(has('services-project')).toBe(false)
    expect(Object.keys(shown())).toHaveLength(3)

    answer(`GET ${HUB}`, hub())
    await send('plugins.changed', { done: true })
    await pick('services-project', 'web')
    expect(Object.keys(shown())).toEqual(['Claude Code', 'Codex'])
    answer(`GET ${HUB}`, hub(AGENTS, [PROJECTS[1]!]))
    await send('plugins.changed', { done: true })
    expect(byTest('services-project').get('button').text()).toBe('All projects')
    expect(Object.keys(shown())).toEqual(['work', 'cx', 'home'])
    answer(`GET ${HUB}`, hub())
    await send('plugins.changed', { done: true })
    expect(Object.keys(shown())).toEqual(['work', 'cx', 'home'])
  })
})

const PAGE = 'https://auth.example.com/authorize?state=S'
const ADDRESS = '/services/callback?state=S&code=C'
const CONNECT = `/api/services/accounts/${ID}/connect`
const CALLBACK = '/api/services/callback'
const isDisabled = () => cardButton().attributes('disabled') !== undefined
async function after(ms: number, what: () => Promise<unknown>) {
  vi.useFakeTimers()
  try {
    await what()
    await vi.advanceTimersByTimeAsync(ms)
  } finally {
    vi.useRealTimers()
  }
  await settle()
}

function leave() {
  wrapper.unmount()
  closeDialog()
  resetSession()
  resetLock()
  resetServices()
  calls.length = 0
}

describe('signing in', () => {
  it('connecting', async () => {
    const opened = vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(OFF))
    answer(`POST ${CONNECT}`, error(424, 'SERVICE_FAILED', 'Jira did not answer.'))
    await press('service-button')
    expect(byTest('service-error').text()).toBe('Jira did not answer.')
    expect(isDisabled()).toBe(false)

    answer(`POST ${CONNECT}`, 'pending')
    await after(40_000, async () => {
      await cardButton().trigger('click')
      expect(has('service-error')).toBe(false)
      await vi.advanceTimersByTimeAsync(39_000)
      expect(isDisabled()).toBe(true)
    })
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(has('unreachable')).toBe(false)
    expect(isDisabled()).toBe(false)
    expect(opened).not.toHaveBeenCalled()

    const connecting = later()
    answer(`POST ${CONNECT}`, connecting.reply)
    await press('service-button')
    expect(isDisabled()).toBe(true)
    connecting.give(ok({ url: PAGE }))
    await settle()
    expect(sent('POST', CONNECT).at(-1)!.body).toBe('{}')
    expect(opened.mock.calls).toEqual([[PAGE]])
    expect(isDisabled()).toBe(true)
  })

  it('can be started again when the page was not left, or is shown again', async () => {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(OFF))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    window.dispatchEvent(new Event('beforeunload', { cancelable: true }))
    await vi.waitFor(() => expect(sent('POST', CONNECT)).toHaveLength(1))
    expect(isDisabled()).toBe(true)

    const asked = new Event('beforeunload', { cancelable: true })
    asked.preventDefault()
    window.dispatchEvent(asked)
    await vi.waitFor(() => expect(isDisabled()).toBe(false))

    await press('service-button')
    expect(isDisabled()).toBe(true)
    window.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: true }))
    await settle()
    expect(isDisabled()).toBe(false)
  })

  it('can be started again when the sign-in page did not come', async () => {
    const navigation = new EventTarget()
    vi.stubGlobal('navigation', navigation)
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(OFF))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    expect(isDisabled()).toBe(true)
    navigation.dispatchEvent(new Event('navigateerror'))
    await settle()
    expect(isDisabled()).toBe(false)

    await after(40_000, async () => {
      await cardButton().trigger('click')
      await vi.advanceTimersByTimeAsync(39_000)
      expect(isDisabled()).toBe(true)
    })
    expect(isDisabled()).toBe(false)
  })

  it('says what to do when the address is not allowed', async () => {
    const origin = vi.spyOn(browser, 'origin')
    for (const here of ['http://localhost:7801', 'http://127.0.0.1:7801']) {
      origin.mockReturnValue(here)
      await show(list(OFF))
      expect(has('service-address')).toBe(false)
      leave()
    }
    origin.mockReturnValue('https://hub.example.com')
    await show(list(OFF))
    expect(byTest('service-address').text()).toBe(
      'If Jira says this address is not allowed, open the Hub with localhost on the computer it runs on and connect there. Or ask your Jira admin to allow https://hub.example.com.',
    )
    answer('GET /api/services', list(connected()))
    await send('services.changed')
    expect(has('service-address')).toBe(false)
  })

  async function comeBack(address = ADDRESS, services = OFF) {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(services))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    leave()
    await open(address)
    await hello()
  }
  const callbacks = () => sent('POST', CALLBACK).map((c) => JSON.parse(c.body!))
  const isAtServices = () => [router.currentRoute.value.fullPath, ui.dialog, ui.section]

  it('coming back from the service', async () => {
    const finishing = later()
    answer(`POST ${CALLBACK}`, finishing.reply)
    await comeBack()
    expect(isAtServices()).toEqual(['/', 'settings', 'services'])
    expect(byTest('service-signing-in').text()).toBe('Signing in…')
    expect(isDisabled()).toBe(true)
    expect(callbacks()).toEqual([{ state: 'S', code: 'C' }])
    expect(reads()).toBe(1)

    answer('GET /api/services', list(connected()))
    finishing.give(ok({ service: 'jira', account: ID }))
    await settle()
    expect(reads()).toBe(2)
    expect(has('service-signing-in')).toBe(false)
    expect(cardButton().text()).toBe('Disconnect')
    expect(callbacks()).toHaveLength(1)
  })

  it.each([
    ['&iss=https%3A%2F%2Fa.example%2Fb', { iss: 'https://a.example/b' }],
    ['', {}],
    ['&iss=https%3A%2F%2Fa.example&iss=https%3A%2F%2Fb.example', {}],
  ])('coming back from the service with the issuer %j', async (query, iss) => {
    answer(`POST ${CALLBACK}`, ok({ service: 'jira', account: ID }), ok({ service: 'jira', account: ID }))
    await comeBack(`/services/callback?state=S&code=C${query}`)
    expect(callbacks()).toEqual([{ state: 'S', code: 'C', ...iss }])
    leave()
    await comeBack(`/services/callback?state=S&error=server_error${query}`)
    expect(callbacks()).toEqual([{ state: 'S', error: 'server_error', ...iss }])
  })

  it('coming back from the service: 30 seconds are not too long', async () => {
    answer(`POST ${CALLBACK}`, 'pending')
    await after(30_000, () => comeBack())
    expect(has('service-signing-in')).toBe(true)
    expect(has('service-error')).toBe(false)
  })

  it('coming back from the service with an error', async () => {
    answer(`POST ${CALLBACK}`, error(424, 'SERVICE_FAILED', 'Jira said: No.'))
    await comeBack('/services/callback?state=S&error=server_error&error_description=No.')
    expect(callbacks()).toEqual([{ state: 'S', error: 'server_error', errorDescription: 'No.' }])
  })

  it('coming back while locked', async () => {
    answer(`POST ${CALLBACK}`, ok({ service: 'jira', account: ID }))
    await show(list(OFF))
    leave()
    answer('GET /api/auth/state', state(true, true, undefined, { locked: true }))
    await open(ADDRESS)
    expect(has('lock-screen')).toBe(true)
    expect(router.currentRoute.value.fullPath).toBe('/')
    expect(callbacks()).toEqual([])

    markUnlocked()
    await settle()
    expect(isAtServices()).toEqual(['/', 'settings', 'services'])
    expect(callbacks()).toEqual([{ state: 'S', code: 'C' }])
    lockNow()
    await settle()
    markUnlocked()
    await settle()
    expect(callbacks()).toHaveLength(1)
  })

  it('a sign-in that did not work', async () => {
    const over = 'This sign-in is over. Start it again.'
    for (const [reply, reason] of [
      [error(409, 'SIGN_IN_OVER', over), over],
      [error(424, 'SERVICE_FAILED', 'Jira said: No.'), 'Jira said: No.'],
      [error(409, 'SIGN_IN_CANCELLED', 'The sign-in was cancelled.'), null],
    ] as const) {
      answer(`POST ${CALLBACK}`, reply)
      await comeBack()
      expect(has('service-error') ? byTest('service-error').text() : null).toBe(reason)
      expect(has('service-signing-in')).toBe(false)
      expect(isDisabled()).toBe(false)
      leave()
    }

    answer(`POST ${CALLBACK}`, 'pending')
    await after(40_000, () => comeBack())
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(isDisabled()).toBe(false)
    expect(has('unreachable')).toBe(false)
    await send('services.changed')
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    answer('GET /api/services', list(connected()))
    await send('services.changed')
    expect(has('service-error')).toBe(false)
  })

  it('without knowing which service it was, it is said above them', async () => {
    const finishing = later()
    answer(`POST ${CALLBACK}`, finishing.reply)
    await start(list(OFF))
    leave()
    await open(ADDRESS)
    expect(byTest('services-signing-in').text()).toBe('Signing in…')
    expect(has('service-signing-in')).toBe(false)
    finishing.give(error(424, 'SERVICE_FAILED', 'Jira said: No.'))
    await settle()
    expect(has('services-signing-in')).toBe(false)
    expect(byTest('services-error').text()).toBe('Jira said: No.')
  })

  it('reloading sends nothing again', async () => {
    await start(list(OFF))
    leave()
    await open('/services/callback')
    expect(isAtServices()).toEqual(['/', 'settings', 'services'])
    expect(callbacks()).toEqual([])
    expect(has('service-signing-in')).toBe(false)
  })

  it('disconnecting', async () => {
    const SIGN_IN = `/api/services/accounts/${ID}/sign-in`
    await show(list(connected()))
    answer(`DELETE ${SIGN_IN}`, error(500, 'INTERNAL', 'The Hub could not save it.'))
    await press('service-button')
    expect(byTest('service-error').text()).toBe('The Hub could not save it.')
    expect(cardButton().text()).toBe('Disconnect')

    answer(`DELETE ${SIGN_IN}`, 'pending')
    await after(40_000, async () => {
      await cardButton().trigger('click')
      await vi.advanceTimersByTimeAsync(39_000)
      expect(isDisabled()).toBe(true)
    })
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(cardButton().text()).toBe('Disconnect')
    expect(isDisabled()).toBe(false)
    expect(has('unreachable')).toBe(false)

    answer(`DELETE ${SIGN_IN}`, { status: 204 })
    await press('service-button')
    expect(reads()).toBe(1)
    answer('GET /api/services', list(OFF))
    await send('services.changed')
    expect(card().text()).toBe('JiraRead and change Jira issuesConnect')
  })

  it('signing out forgets what was under way', async () => {
    const opened = vi.spyOn(browser, 'open').mockImplementation(() => {})
    const connecting = later()
    await show(list(OFF))
    answer(`POST ${CONNECT}`, connecting.reply)
    await press('service-button')
    session.signedIn = false
    await settle()
    connecting.give(ok({ url: PAGE }))
    await settle()
    expect(opened).not.toHaveBeenCalled()
  })
})

describe("a service with an app of the user's own", () => {
  const APP = `/api/services/accounts/${ID}/app`
  const HINT = 'In the <b>settings</b> of your app.'
  const needsApp = (clientId: string | null, over: Partial<Account> = {}): Account => ({
    ...OFF,
    app: { hint: HINT, clientId, hasSecret: null },
    ...over,
  })
  const input = () => card().get<HTMLInputElement>('[data-test=service-client-id]')
  const type = async (text: string) => {
    await input().setValue(text)
    await settle()
  }
  const requests = () =>
    calls
      .filter((c) => [APP, CONNECT].includes(c.path))
      .map((c) => [c.method, c.path, JSON.parse(c.body!)])

  it('cannot be connected without a Client ID', async () => {
    await show(list(needsApp(null)))
    const label = card().get(`label[for="${input().element.id}"]`)
    expect(label.text()).toBe('Client ID')
    const hint = card().get(`[id="${input().attributes('aria-describedby')}"]`)
    expect(hint.text()).toBe(HINT)
    expect(hint.element.children).toHaveLength(0)
    expect(input().element.value).toBe('')
    expect(isDisabled()).toBe(true)
    await type('  ')
    expect(isDisabled()).toBe(true)
    await type('12.34')
    expect(isDisabled()).toBe(false)
    expect(requests()).toEqual([])
  })

  it('saves a new one before it connects, and an old one not again', async () => {
    const opened = vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(needsApp(null)))
    const saving = later()
    answer(`PUT ${APP}`, saving.reply)
    answer(`POST ${CONNECT}`, error(424, 'SERVICE_FAILED', 'Jira did not answer.'), ok({ url: PAGE }))
    await type(' 12.34 ')
    await press('service-button')
    expect(isDisabled()).toBe(true)
    const put = ['PUT', APP, { clientId: '12.34' }]
    expect(requests()).toEqual([put])
    saving.give(ok(needsApp('12.34')))
    await settle()
    const connect = ['POST', CONNECT, {}]
    expect(requests()).toEqual([put, connect])
    expect(byTest('service-error').text()).toBe('Jira did not answer.')

    await press('service-button')
    expect(requests()).toEqual([put, connect, connect])
    expect(opened.mock.calls).toEqual([[PAGE]])
  })

  it('shows the one it has, which is not saved again', async () => {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(needsApp('12.34')))
    expect(input().element.value).toBe('12.34')
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    expect(requests()).toEqual([['POST', CONNECT, {}]])
  })

  it('does not connect when it could not be saved', async () => {
    await show(list(needsApp('12.34')))
    answer(`PUT ${APP}`, error(400, 'BAD_REQUEST', 'No spaces.'))
    await type('5 6')
    await press('service-button')
    expect(byTest('service-error').text()).toBe('No spaces.')
    expect(requests()).toEqual([['PUT', APP, { clientId: '5 6' }]])
    expect(input().element.value).toBe('5 6')
    expect(isDisabled()).toBe(false)
  })

  it('has the input only while it is not connected', async () => {
    const { tools } = connected()
    await show(list(needsApp('12.34', { ...connected(), app: { hint: HINT, clientId: '12.34', hasSecret: null } })))
    expect(has('service-app')).toBe(false)
    expect(isDisabled()).toBe(false)

    answer('GET /api/services', list(needsApp('12.34', { state: 'signInAgain', tools })))
    await send('services.changed')
    expect(input().element.value).toBe('12.34')
    expect(cardButton().text()).toBe('Sign in again')

    answer('GET /api/services', list(OFF))
    await send('services.changed')
    expect(has('service-app')).toBe(false)
    expect(isDisabled()).toBe(false)
  })

  it('has no input in a project', async () => {
    const projects = [{ key: 'web', name: 'web', root: 'web', set: {}, problems: {} }]
    const hub = { git: true, agents: [agent('A1')], marketplaces: [], plugins: [], projects, jobs: [] }
    answer('GET /api/plugins/hub', ok(hub))
    await show(list(needsApp(null)))
    expect(has('service-app')).toBe(true)
    await pick('services-project', 'web')
    expect(has('service-app')).toBe(false)
  })
})

describe('a service with a client secret', () => {
  const APP = `/api/services/accounts/${ID}/app`
  const HINT = 'In the settings of your app.'
  const needsSecret = (clientId: string | null, hasSecret: boolean | null): Account => ({
    ...OFF,
    app: { hint: HINT, clientId, hasSecret },
  })
  const clientId = () => card().get<HTMLInputElement>('[data-test=service-client-id]')
  const secret = () => card().get<HTMLInputElement>('[data-test=service-client-secret]')
  const type = async (input: () => ReturnType<typeof secret>, text: string) => {
    await input().setValue(text)
    await settle()
  }
  const requests = () =>
    calls
      .filter((c) => [APP, CONNECT].includes(c.path))
      .map((c) => [c.method, c.path, JSON.parse(c.body!)])
  const connect = ['POST', CONNECT, {}]
  const put = (clientId: string, clientSecret: string) => ['PUT', APP, { clientId, clientSecret }]

  it('needs both, and saves them before it connects', async () => {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(needsSecret(null, false)))
    const label = card().get(`label[for="${secret().element.id}"]`)
    expect(label.text()).toBe('Client secret')
    expect(card().get(`[id="${secret().attributes('aria-describedby')}"]`).text()).toBe(HINT)
    expect(secret().attributes('type')).toBe('password')
    expect(secret().attributes('placeholder')).toBeUndefined()
    expect(isDisabled()).toBe(true)
    await type(clientId, '12.34')
    expect(isDisabled()).toBe(true)
    await type(secret, ' ')
    expect(isDisabled()).toBe(true)
    await type(clientId, '')
    await type(secret, ' me ')
    expect(isDisabled()).toBe(true)
    await type(clientId, '12.34')
    expect(isDisabled()).toBe(false)

    answer(`PUT ${APP}`, ok(needsSecret('12.34', true)))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    expect(requests()).toEqual([put('12.34', 'me'), connect])
    expect(secret().element.value).toBe('')
    expect(secret().attributes('placeholder')).toBe('Saved')
  })

  it('asks the browser not to fill in the saved password of the Hub', async () => {
    await show(list(needsSecret(null, false)))
    expect(secret().attributes('autocomplete')).toBe('new-password')
  })

  it('does not save again what it has', async () => {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(needsSecret('12.34', true)))
    expect(secret().element.value).toBe('')
    expect(secret().attributes('placeholder')).toBe('Saved')
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    expect(requests()).toEqual([connect])
  })

  it('saves both when only the secret is new', async () => {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(needsSecret('12.34', true)))
    answer(`PUT ${APP}`, ok(needsSecret('12.34', true)))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await type(secret, 'new')
    await press('service-button')
    expect(requests()).toEqual([put('12.34', 'new'), connect])
  })

  it('needs the secret again for another Client ID', async () => {
    await show(list(needsSecret('12.34', true)))
    await type(clientId, '56.78')
    expect(isDisabled()).toBe(true)
    expect(secret().attributes('placeholder')).toBeUndefined()
    await type(clientId, '12.34')
    expect(isDisabled()).toBe(false)
    expect(secret().attributes('placeholder')).toBe('Saved')
  })

  it('keeps what was typed when it could not be saved', async () => {
    await show(list(needsSecret('12.34', true)))
    answer(`PUT ${APP}`, error(400, 'BAD_REQUEST', 'No spaces.'))
    await type(clientId, '56.78')
    await type(secret, 'a b')
    await press('service-button')
    expect(byTest('service-error').text()).toBe('No spaces.')
    expect(requests()).toEqual([put('56.78', 'a b')])
    expect(clientId().element.value).toBe('56.78')
    expect(secret().element.value).toBe('a b')
  })

  it('keeps a secret typed while another is being saved', async () => {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(needsSecret('12.34', true)))
    const saving = later()
    answer(`PUT ${APP}`, saving.reply)
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await type(secret, 'first')
    await press('service-button')
    await type(secret, 'second')
    saving.give(ok(needsSecret('12.34', true)))
    await settle()
    expect(secret().element.value).toBe('second')
  })

  it('has the input only where a secret is needed and it is not connected', async () => {
    await show(list(needsSecret('12.34', null)))
    expect(has('service-client-id')).toBe(true)
    expect(has('service-client-secret')).toBe(false)
    const { app } = needsSecret('12.34', true)
    answer('GET /api/services', list(connected({ app })))
    await send('services.changed')
    expect(has('service-app')).toBe(false)
  })
})
