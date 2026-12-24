// The plugins dialog (PRD-53): marketplaces, and the plugins they offer to the agents.
import { beforeEach, describe, expect, it } from 'vitest'
import type { Marketplace, OutsidePlugin, Plugin, PluginAgent, PluginJob } from '../src/plugins'
import { texts } from '../src/texts'
import { ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  settle,
  setScreenWidth,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const LIST = 'GET /api/plugins'
const JOBS = 'GET /api/plugins/jobs'
const ADD = 'POST /api/plugins/marketplaces'
const accepted = (job = 'J1') => ({ status: 202, body: { job } })

const agent = (id: string, over: Partial<PluginAgent> = {}): PluginAgent => ({
  id,
  name: `agent-${id}`,
  available: true,
  reason: null,
  error: null,
  ...over,
})
const market = (id: string, over: Partial<Marketplace> = {}): Marketplace => ({
  id,
  name: `market-${id}`,
  url: `https://git.test/${id}.git`,
  refreshedAt: '2026-12-24T15:00:00Z',
  error: null,
  ...over,
})
const plugin = (name: string, over: Partial<Plugin> = {}): Plugin => ({
  marketplace: 'M1',
  name,
  description: null,
  version: '1.0.0',
  skills: 1,
  mcpServers: 0,
  claudeOnlyText: false,
  install: 'yes',
  extras: [],
  installed: false,
  agents: [{ id: 'A1', state: 'off' }],
  ...over,
})
const installed = (name: string, over: Partial<Plugin> = {}) =>
  plugin(name, { installed: true, agents: [{ id: 'A1', state: 'on' }], ...over })
const job = (over: Partial<PluginJob> = {}): PluginJob => ({
  id: 'J1',
  kind: 'install',
  plugin: null,
  marketplace: null,
  agent: null,
  url: null,
  state: 'running',
  step: null,
  error: null,
  failures: [],
  ...over,
})
const failed = (code: string, message = '', over: Partial<PluginJob> = {}) =>
  job({ state: 'failed', error: { code, message }, ...over })

/** What the machine has, as `GET /api/plugins` says it; a test changes it as jobs would. */
interface Hub {
  git: boolean
  agents: PluginAgent[]
  marketplaces: Marketplace[]
  plugins: Plugin[]
  outside: OutsidePlugin[]
  jobs: PluginJob[]
}
let hub: Hub
beforeEach(() => {
  hub = {
    git: true,
    agents: [agent('A1')],
    marketplaces: [market('M1')],
    plugins: [],
    outside: [],
    jobs: [],
  }
})

const listed = () => ({ status: 200, body: structuredClone(hub) })
function answerHub() {
  answer(LIST, listed())
  answer(JOBS, { status: 200, body: { jobs: structuredClone(hub.jobs) } })
}

let seq = 0
/** The hub is `over` now, and says so with an event. */
async function change(done: boolean, over: Partial<Hub> = {}) {
  Object.assign(hub, over)
  answerHub()
  lastSocket().serverSend({
    machine: 'local',
    seq: ++seq,
    type: 'plugins.changed',
    session: null,
    data: { done },
  })
  await settle()
}

const press = async (test: string) => {
  await wrapper.get(`[data-test=${test}]`).trigger('click')
  await settle()
}

/** Signed in on /, the events connected. */
async function start() {
  seq = 0
  answer('GET /api/auth/state', state(true, true))
  await open('/')
  lastSocket().serverOpen()
  lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

/** The dialog open on `over`. */
async function openPlugins(over: Partial<Hub> = {}) {
  Object.assign(hub, over)
  answerHub()
  await start()
  await press('plugins')
}

const dialog = () => wrapper.get('[role=dialog]')
const has = (test: string) => dialog().find(`[data-test=${test}]`).exists()
const textOf = (test: string) => dialog().get(`[data-test=${test}]`).text()
const row = (name: string) => dialog().get(`[data-test=plugin][data-name="${name}"]`)
const rowNames = () => dialog().findAll('[data-test=plugin]').map((r) => r.attributes('data-name'))
const inRow = (name: string, test: string) =>
  row(name)
    .findAll(`[data-test=${test}]`)
    .map((n) => n.text())
const install = (name: string) => row(name).find('[data-test=plugin-install]')
const canInstall = (name: string) =>
  install(name).exists() && install(name).attributes('disabled') === undefined
const marketRow = (id: string) => dialog().get(`[data-test=marketplace][data-id=${id}]`)
const sent = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key)
const changes = () => calls.filter((c) => c.method !== 'GET' && c.path.startsWith('/api/plugins'))

describe('the plugins dialog', () => {
  it('the sidebar opens it', async () => {
    setScreenWidth(320)
    answerHub()
    await start()
    await press('machines')
    ui.drawer = true
    await press('plugins')
    expect(ui.drawer).toBe(false)
    expect(ui.dialog).toBe('plugins')
    expect(wrapper.findAll('[role=dialog]')).toHaveLength(1)
    expect(dialog().get('h2').text()).toBe('Plugins')
    expect(wrapper.get('[data-test=plugins]').attributes('aria-label')).toBe('Plugins')
    expect(textOf('plugins-trust')).toBe(texts.pluginsTrust)
    expect(textOf('plugins-when')).toBe(texts.pluginsWhen)
  })

  it('what it shows without a list', async () => {
    const first = later()
    await start()
    answer(LIST, first.reply)
    await press('plugins')
    expect(textOf('plugins-loading')).toBe('Loading plugins…')
    first.give(error(500, 'INTERNAL', 'Something went wrong; see logs/core.log.'))
    await settle()
    expect(has('plugins-loading')).toBe(false)
    expect(has('no-marketplaces')).toBe(false)
    expect(textOf('plugins-error')).toBe('Something went wrong; see logs/core.log.')

    hub.marketplaces = []
    answerHub()
    expect(textOf('plugins-retry')).toBe('Try again')
    await press('plugins-retry')
    expect(has('plugins-error')).toBe(false)
    expect(textOf('no-marketplaces')).toBe('No marketplaces yet. Add one to see its plugins.')
    expect(has('plugin-search')).toBe(false)
  })

  it("a plugin's row", async () => {
    await openPlugins({
      plugins: [
        plugin('docs', { version: null, skills: null, mcpServers: null, install: 'unchecked' }),
        plugin('jira', { description: 'Reads <b>tickets</b>', version: '1.12.1', skills: 5 }),
        installed('linear', { version: '2.0.0', skills: 1, mcpServers: 1 }),
      ],
    })
    expect(rowNames()).toEqual(['linear', 'docs', 'jira'])
    expect(inRow('linear', 'plugin-facts')).toEqual(['2.0.0 · 1 skill · 1 MCP server'])
    expect(inRow('jira', 'plugin-facts')).toEqual(['1.12.1 · 5 skills'])
    expect(inRow('docs', 'plugin-facts')).toEqual([])
    // Words from outside are text, not HTML.
    expect(inRow('jira', 'plugin-description')).toEqual(['Reads <b>tickets</b>'])
    expect(install('linear').exists()).toBe(false)
  })

  it.each<[string, Partial<Plugin>, string]>([
    ['one extra', { install: 'extras', extras: ['hooks'] }, "Can't install: it also has hooks."],
    [
      'two extras',
      { install: 'extras', extras: ['agents', 'hooks'] },
      "Can't install: it also has agents and hooks.",
    ],
    [
      'three extras, and shared files',
      { install: 'extras', extras: ['agents', 'hooks', 'commands', 'shared files'] },
      "Can't install: it also has agents, hooks and commands.",
    ],
    [
      'only shared files',
      { install: 'extras', extras: ['shared files'] },
      "Can't install: its skills share files outside their folders.",
    ],
    ['settings', { install: 'settings' }, "Can't install: it needs settings."],
    ['dependencies', { install: 'dependencies' }, "Can't install: it needs other plugins."],
    ['empty', { install: 'empty' }, "Can't install: it has no skills or MCP servers."],
    ['source', { install: 'source' }, "Can't install: this source type isn't supported."],
    ['unreadable', { install: 'unreadable' }, "Can't install: couldn't read this plugin."],
    ['same name', { install: 'same_name' }, 'Another plugin named "jira" is installed.'],
  ])('why a plugin cannot be installed: %s', async (_, over, why) => {
    await openPlugins({ plugins: [plugin('jira', over)] })
    expect(install('jira').exists()).toBe(false)
    expect(inRow('jira', 'plugin-why')).toEqual([why])
  })

  it('why a plugin cannot be installed: not checked is no reason', async () => {
    const unknown = { version: null, skills: null, mcpServers: null, claudeOnlyText: null }
    await openPlugins({
      plugins: [
        plugin('jira', { install: 'unchecked', ...unknown }),
        // Installed, and its marketplace was refreshed since.
        installed('docs', { install: 'unchecked' }),
      ],
    })
    expect(inRow('jira', 'plugin-unchecked')).toEqual(['Not checked yet'])
    expect(canInstall('jira')).toBe(true)
    expect(inRow('jira', 'plugin-why')).toEqual([])
    expect(inRow('docs', 'plugin-unchecked')).toEqual([])
    expect(install('docs').exists()).toBe(false)
  })

  it('notes about a plugin', async () => {
    await openPlugins({
      plugins: [
        plugin('jira', { claudeOnlyText: true }),
        plugin('docs', { mcpServers: 2 }),
        plugin('plain'),
      ],
    })
    expect(inRow('jira', 'plugin-note')).toEqual([
      'Some skills use Claude-only text and may not fully work in other agents.',
    ])
    expect(inRow('docs', 'plugin-note')).toEqual([
      'Its MCP server may ask you to sign in inside the agent.',
    ])
    expect(inRow('plain', 'plugin-note')).toEqual([])
    expect(canInstall('jira')).toBe(true)
    expect(canInstall('docs')).toBe(true)
  })

  it('search', async () => {
    await openPlugins({
      plugins: [plugin('Jira'), plugin('docs', { description: 'For JIRA too' }), plugin('other')],
    })
    const search = dialog().get('[data-test=plugin-search]')
    await search.setValue('jira')
    expect(rowNames()).toEqual(['Jira', 'docs'])
    await search.setValue('nope')
    expect(rowNames()).toEqual([])
    expect(textOf('no-plugins-match')).toBe('No plugins match "nope".')
    await search.setValue(' ')
    expect(rowNames()).toEqual(['Jira', 'docs', 'other'])
    expect(has('no-plugins-match')).toBe(false)
  })

  it('installed outside the Hub', async () => {
    const found = (name: string, over: Partial<OutsidePlugin> = {}): OutsidePlugin => ({
      agent: 'A1',
      name,
      marketplace: 'own',
      version: '1.0.0',
      enabled: true,
      ...over,
    })
    await openPlugins({
      agents: [agent('A1'), agent('A2')],
      plugins: [
        plugin('jira', {
          agents: [
            { id: 'A1', state: 'outside_on' },
            { id: 'A2', state: 'outside_off' },
          ],
        }),
        plugin('left', {
          agents: [
            { id: 'A1', state: 'leftover' },
            { id: 'A2', state: 'off' },
          ],
        }),
      ],
      outside: [found('JIRA'), found('left'), found('mine'), found('theirs', { enabled: false })],
    })
    expect(inRow('jira', 'plugin-agent-note')).toEqual([
      'agent-A1 · Installed outside the Hub · On',
      'agent-A2 · Installed outside the Hub · Off',
    ])
    expect(inRow('left', 'plugin-agent-note')).toEqual(['agent-A1 · Installed outside the Hub'])
    expect(canInstall('left')).toBe(true)

    const others = dialog().findAll('[data-test=outside-plugin]')
    expect(others.map((o) => o.get('p').text())).toEqual(['mine', 'theirs'])
    expect(others.map((o) => o.get('[data-test=outside-state]').text())).toEqual(['On', 'Off'])
    for (const other of others) {
      expect(other.text()).toContain('Installed outside the Hub')
      expect(other.find('button').exists()).toBe(false)
    }
    const last = row('left').element
    expect(last.compareDocumentPosition(others[0]!.element)).toBe(Node.DOCUMENT_POSITION_FOLLOWING)
  })
})

describe('marketplaces', () => {
  const field = () => dialog().get<HTMLInputElement>('[data-test=marketplace-url]')
  async function add(url: string) {
    await field().setValue(url)
    await dialog().get('[data-test=marketplace-form]').trigger('submit')
    await settle()
  }

  it('adds a marketplace', async () => {
    await openPlugins({ marketplaces: [] })
    expect(textOf('marketplace-form')).toContain('Add a marketplace')
    expect(field().attributes('placeholder')).toBe('owner/repo or Git address')
    answer(ADD, accepted())
    const adding = { kind: 'add_marketplace', url: 'https://github.com/x/qa.git' } as const
    hub.jobs = [job({ ...adding, step: 'downloading' })]
    answerHub()
    await add('x/qa')
    expect(JSON.parse(sent(ADD)[0]!.body!)).toEqual({ url: 'x/qa' })
    expect(field().element.value).toBe('')
    expect(textOf('marketplace-adding')).toBe('https://github.com/x/qa.git · Downloading…')

    // It goes on without the dialog, which can be closed.
    await dialog().get('button[aria-label=Close]').trigger('click')
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
    await press('plugins')
    expect(has('marketplace-adding')).toBe(true)
    await change(true, { jobs: [], marketplaces: [market('M1')], plugins: [plugin('jira')] })
    expect(has('marketplace-adding')).toBe(false)
    expect(marketRow('M1').get('[data-test=marketplace-name]').text()).toBe('market-M1')
    expect(marketRow('M1').get('[data-test=marketplace-address]').text()).toBe(
      'https://git.test/M1.git',
    )
    expect(rowNames()).toEqual(['jira'])
  })

  it.each([
    [400, 'BAD_URL', 'Enter a Git address or a GitHub owner/repo.'],
    [
      400,
      'URL_HAS_SECRET',
      'Remove the password or token from the address. Sign in to Git on this computer instead.',
    ],
    [409, 'ALREADY_ADDED', 'This marketplace is already added.'],
    [424, 'GIT_NOT_FOUND', "Git isn't installed on this computer."],
    [500, 'INTERNAL', 'the core said'],
  ])('why it was not added: refused with %s %s', async (status, code, why) => {
    await openPlugins()
    answer(ADD, error(status, code, 'the core said'))
    await add('typed')
    expect(textOf('plugin-failure')).toBe(why)
    expect(field().element.value).toBe('typed')
  })

  it.each([
    [
      'DOWNLOAD_FAILED',
      "Couldn't download it. Check the address, and that Git on this computer can read this repository.",
    ],
    ['NOT_A_MARKETPLACE', 'This repository has no .claude-plugin/marketplace.json.'],
    ['BAD_MARKETPLACE', "Couldn't read its marketplace.json. <i>said</i>"],
    ['ALREADY_ADDED', 'This marketplace is already added.'],
    ['TIMED_OUT', 'It took longer than 5 minutes. Try again.'],
    ['INTERNAL', '<i>said</i>'],
  ])('why it was not added: the job failed with %s', async (code, why) => {
    const url = 'https://git.test/x.git'
    await openPlugins({
      jobs: [failed(code, '<i>said</i>', { kind: 'add_marketplace', url })],
    })
    const failure = dialog().get('[data-test=plugin-failure]')
    expect(failure.get('p').text()).toBe(`${url}: ${why}`)
    const detail = failure.find('[data-test=plugin-failure-detail]')
    expect(detail.exists() ? detail.text() : null).toBe(
      code === 'DOWNLOAD_FAILED' ? '<i>said</i>' : null,
    )
    expect(failure.find('button').exists()).toBe(false)
  })

  it('without git', async () => {
    await openPlugins({ git: false })
    expect(textOf('no-git')).toBe("Git isn't installed on this computer.")
    expect(dialog().get('[data-test=marketplace-add]').attributes('disabled')).toBeDefined()
    await add('x/qa')
    expect(changes()).toEqual([])
  })

  it('refreshes a marketplace', async () => {
    await openPlugins({
      marketplaces: [market('M1'), market('M2', { error: 'marketplace.json <b>broken</b>' })],
      plugins: [plugin('jira')],
    })
    expect(marketRow('M2').get('[data-test=marketplace-error]').text()).toBe(
      'marketplace.json <b>broken</b>',
    )
    const refresh = () => marketRow('M1').get<HTMLElement>('[data-test=marketplace-refresh]')
    const REFRESH = 'POST /api/plugins/marketplaces/M1/refresh'
    answer(REFRESH, accepted())
    hub.jobs = [job({ kind: 'refresh', marketplace: 'M1', step: 'downloading' })]
    answerHub()
    refresh().element.focus()
    await refresh().trigger('click')
    await settle()
    expect(refresh().text()).toBe('Downloading…')
    expect(refresh().attributes('aria-disabled')).toBe('true')
    expect(document.activeElement).toBe(refresh().element)
    await refresh().trigger('click')
    expect(sent(REFRESH)).toHaveLength(1)
    expect(marketRow('M2').get('[data-test=marketplace-refresh]').text()).toBe('Refresh')

    await change(true, {
      jobs: [failed('DOWNLOAD_FAILED', 'fatal: no', { kind: 'refresh', marketplace: 'M1' })],
    })
    expect(refresh().text()).toBe('Refresh')
    const failure = marketRow('M1').get('[data-test=plugin-failure]')
    expect(failure.get('p').text()).toBe(texts.pluginDownloadFailed('this computer'))
    expect(failure.get('[data-test=plugin-failure-detail]').text()).toBe('fatal: no')
    expect(rowNames()).toEqual(['jira'])
    await failure.get('[data-test=plugin-try-again]').trigger('click')
    await settle()
    expect(sent(REFRESH)).toHaveLength(2)
  })

  it('removes a marketplace', async () => {
    await openPlugins()
    const REMOVE = 'DELETE /api/plugins/marketplaces/M1'
    const inMarket = async (test: string) => {
      await marketRow('M1').get(`[data-test=${test}]`).trigger('click')
      await settle()
    }
    const failure = () => marketRow('M1').get('[data-test=plugin-failure]').text()
    await inMarket('marketplace-remove')
    expect(marketRow('M1').get('[data-test=marketplace-remove-text]').text()).toBe(
      'Remove "market-M1" from this computer?',
    )
    await inMarket('marketplace-cancel-remove')
    expect(marketRow('M1').find('[data-test=marketplace-remove-text]').exists()).toBe(false)
    expect(changes()).toEqual([])

    answer(REMOVE, {
      status: 409,
      body: { error: { code: 'PLUGINS_INSTALLED', message: 'core', detail: 'jenkins, jira' } },
    })
    await inMarket('marketplace-remove')
    await inMarket('marketplace-confirm-remove')
    expect(failure()).toBe('Remove these plugins first: jenkins, jira')

    answer(REMOVE, error(409, 'BUSY', 'core'))
    await inMarket('marketplace-remove')
    await inMarket('marketplace-confirm-remove')
    expect(failure()).toBe('This marketplace is busy. Try again in a moment.')

    answer(REMOVE, { status: 204 })
    hub.marketplaces = []
    answerHub()
    await inMarket('marketplace-remove')
    await inMarket('marketplace-confirm-remove')
    expect(sent(REMOVE)).toHaveLength(3)
    expect(has('marketplace')).toBe(false)
    expect(has('no-marketplaces')).toBe(true)
  })
})
