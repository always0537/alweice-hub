// The plugins dialog (PRD-53): marketplaces, and the plugins they offer to the agents.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import type { Marketplace, OutsidePlugin, Plugin, PluginAgent, PluginJob } from '../src/plugins'
import { textLines } from '../src/textLines'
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

  describe('a long description', () => {
    /** How many characters fit on a line: jsdom has no layout. */
    let perLine: number
    let resized: (() => void)[]
    beforeEach(() => {
      perLine = 100
      resized = []
      vi.spyOn(textLines, 'isOver').mockImplementation(
        (el, lines) => el.textContent!.trim().length > lines * perLine,
      )
      const observer = class {
        constructor(report: () => void) {
          resized.push(report)
        }
        observe() {}
        unobserve() {}
        disconnect() {}
      }
      vi.stubGlobal('ResizeObserver', observer)
    })
    afterEach(() => void vi.restoreAllMocks())

    async function fit(characters: number) {
      perLine = characters
      for (const report of resized) report()
      await settle()
    }
    const long = `${'word '.repeat(339)}last.`
    const more = (name: string) => row(name).find<HTMLElement>('[data-test=plugin-more]')
    const isCut = (name: string) =>
      row(name).get('[data-test=plugin-description]').classes('line-clamp-2')

    it('shows two lines of it, and the rest on request', async () => {
      expect(long).toHaveLength(1700)
      await openPlugins({
        plugins: [
          plugin('jira', { description: long }),
          plugin('two', { description: 'x'.repeat(200) }),
          plugin('one', { description: 'short' }),
          plugin('none'),
        ],
      })
      for (const name of ['two', 'one', 'none']) expect(more(name).exists()).toBe(false)
      expect(more('jira').text()).toBe('Show more')
      expect(more('jira').attributes('aria-expanded')).toBe('false')
      expect(isCut('jira')).toBe(true)

      const button = more('jira').element
      button.focus()
      await more('jira').trigger('click')
      expect(more('jira').text()).toBe('Show less')
      expect(more('jira').attributes('aria-expanded')).toBe('true')
      expect(isCut('jira')).toBe(false)
      expect(document.activeElement).toBe(button)
      await more('jira').trigger('click')
      expect(more('jira').text()).toBe('Show more')
      expect(isCut('jira')).toBe(true)
      expect(document.activeElement).toBe(button)
    })

    it('is searched whole', async () => {
      await openPlugins({ plugins: [plugin('jira', { description: long }), plugin('docs')] })
      await dialog().get('[data-test=plugin-search]').setValue('LAST.')
      expect(rowNames()).toEqual(['jira'])
    })

    it('stays open or closed when the list is read again', async () => {
      const plugins = [
        plugin('jira', { description: long }),
        plugin('docs', { description: long }),
      ]
      await openPlugins({ plugins })
      await more('jira').trigger('click')
      await change(true, { plugins: plugins.map((p) => ({ ...p, description: `${long} New.` })) })
      expect([isCut('jira'), isCut('docs')]).toEqual([false, true])
      await change(true, { plugins: plugins.map((p) => ({ ...p, description: 'short' })) })
      expect([more('jira').exists(), more('docs').exists()]).toEqual([false, false])
    })

    it('is measured again when the width changes', async () => {
      await openPlugins({ plugins: [plugin('jira', { description: 'x'.repeat(150) })] })
      expect(more('jira').exists()).toBe(false)
      await fit(50)
      expect(more('jira').text()).toBe('Show more')
      await more('jira').trigger('click')
      await fit(40)
      expect(more('jira').text()).toBe('Show less')
      expect(isCut('jira')).toBe(false)
      await fit(100)
      expect(more('jira').exists()).toBe(false)
      await fit(50)
      expect(more('jira').text()).toBe('Show less')
    })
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

const INSTALL = 'POST /api/plugins/installed'
const switchKey = (name: string, id: string) =>
  `PUT /api/plugins/installed/${name}/agents/${id}`
const inside = async (name: string, test: string) => {
  await row(name).get(`[data-test=${test}]`).trigger('click')
  await settle()
}
const agentIn = (name: string, id: string) =>
  row(name).get(`[data-test=plugin-agent][data-id=${id}]`)
const switchOf = (name: string, id: string) =>
  agentIn(name, id).get<HTMLButtonElement>('[role=switch]')
const switchesIn = (name: string) => row(name).findAll('[role=switch]')
const two = [agent('A1'), agent('A2')]
const states = (a: Plugin['agents'][0]['state'], b: Plugin['agents'][0]['state']) => [
  { id: 'A1', state: a },
  { id: 'A2', state: b },
]

describe('changing plugins', () => {
  it('installs a plugin', async () => {
    await openPlugins({ plugins: [installed('docs'), plugin('jira'), plugin('linear')] })
    const mine = { plugin: 'linear', marketplace: 'M1' }
    const asked = later()
    answer(INSTALL, asked.reply)
    const button = install('linear').element as HTMLElement
    button.focus()
    await inside('linear', 'plugin-install')
    // Nothing else is asked first.
    expect(JSON.parse(sent(INSTALL)[0]!.body!)).toEqual({ marketplace: 'M1', plugin: 'linear' })
    expect(install('linear').text()).toBe('Waiting…')
    expect(install('jira').text()).toBe('Install')

    hub.jobs = [job({ ...mine, state: 'waiting' })]
    answerHub()
    asked.give(accepted())
    await settle()
    expect(install('linear').text()).toBe('Waiting…')
    await change(false, { jobs: [job({ ...mine, step: 'downloading' })] })
    expect(install('linear').text()).toBe('Downloading…')
    await change(false, { jobs: [job({ ...mine, step: 'installing' })] })
    expect(install('linear').text()).toBe('Installing…')
    expect(document.activeElement).toBe(button)
    await inside('linear', 'plugin-install')
    expect(sent(INSTALL)).toHaveLength(1)

    const li = row('linear').element
    await change(true, {
      jobs: [],
      plugins: [installed('docs'), plugin('jira'), installed('linear')],
    })
    expect(install('linear').exists()).toBe(false)
    expect(switchOf('linear', 'A1').attributes('aria-checked')).toBe('true')
    expect(rowNames()).toEqual(['docs', 'jira', 'linear'])
    expect(row('linear').element).toBe(li)
    expect(document.activeElement).toBe(li)

    await dialog().get('button[aria-label=Close]').trigger('click')
    await press('plugins')
    expect(rowNames()).toEqual(['docs', 'linear', 'jira'])
  })

  it('no agent to install in: none is registered', async () => {
    await openPlugins({ agents: [], plugins: [plugin('jira', { agents: [] })] })
    expect(install('jira').attributes('disabled')).toBeDefined()
    expect(inRow('jira', 'plugin-why')).toEqual(['Add an agent in Agent settings first.'])
  })

  it('no agent to install in: all have their own', async () => {
    await openPlugins({
      agents: [...two, agent('A3', { available: false, reason: 'CLI not found.' })],
      plugins: [
        plugin('jira', { agents: [...states('outside_on', 'outside_off'), { id: 'A3', state: 'off' }] }),
      ],
    })
    expect(install('jira').exists()).toBe(false)
    expect(inRow('jira', 'plugin-why')).toEqual([
      'Already installed outside the Hub in every agent.',
    ])
  })

  it('no agent to install in: each says why', async () => {
    await openPlugins({
      agents: [agent('A1', { available: false, reason: 'CLI not found.' }), agent('A2')],
      plugins: [plugin('jira', { agents: states('off', 'cant_use') })],
    })
    expect(install('jira').attributes('disabled')).toBeDefined()
    expect(inRow('jira', 'plugin-why')).toEqual([])
    expect(inRow('jira', 'plugin-agent-note')).toEqual([
      "agent-A1 isn't available: CLI not found.",
      "agent-A2 can't use this plugin's MCP server.",
    ])
  })

  it('no agent to install in: none of them is available', async () => {
    await openPlugins({
      agents: [agent('A1', { available: false, reason: 'CLI not found.' })],
      plugins: [plugin('jira')],
    })
    expect(install('jira').attributes('disabled')).toBeDefined()
    expect(inRow('jira', 'plugin-agent-note')).toEqual(["agent-A1 isn't available: CLI not found."])
  })

  it('no agent to install in: found out by the core', async () => {
    await openPlugins({ plugins: [plugin('jira')] })
    answer(INSTALL, error(409, 'NO_AGENTS', 'No agent can take this plugin.'))
    hub.agents = [agent('A1', { available: false, reason: 'CLI not found.' })]
    answerHub()
    calls.length = 0
    await inside('jira', 'plugin-install')
    expect(sent(LIST)).toHaveLength(1)
    expect(inRow('jira', 'plugin-agent-note')).toEqual(["agent-A1 isn't available: CLI not found."])
    expect(dialog().text()).not.toContain('Add an agent')
    expect(has('plugin-failure')).toBe(false)
    // The same when a job found out: the row says why, there is nothing to try again.
    await change(true, {
      jobs: [failed('NO_AGENTS', 'core', { plugin: 'jira', marketplace: 'M1' })],
    })
    expect(has('plugin-failure')).toBe(false)
  })

  it('installed by another page meanwhile', async () => {
    await openPlugins({ plugins: [plugin('jira')] })
    answer(INSTALL, error(409, 'ALREADY_INSTALLED', 'This plugin is already installed.'))
    hub.plugins = [installed('jira')]
    answerHub()
    await inside('jira', 'plugin-install')
    expect(switchesIn('jira')).toHaveLength(1)
    expect(has('plugin-failure')).toBe(false)
  })

  it('switches one agent', async () => {
    await openPlugins({
      agents: two,
      plugins: [installed('jira', { agents: states('on', 'on') })],
    })
    expect(switchesIn('jira').map((s) => s.attributes('aria-label'))).toEqual([
      'agent-A1',
      'agent-A2',
    ])
    const OFF = switchKey('jira', 'A2')
    answer(OFF, accepted())
    const off = { kind: 'turn_off', plugin: 'jira', marketplace: 'M1', agent: 'A2' } as const
    hub.jobs = [job({ ...off, step: 'changing' })]
    answerHub()
    await switchOf('jira', 'A2').trigger('click')
    await settle()
    expect(changes()).toHaveLength(1)
    expect(JSON.parse(sent(OFF)[0]!.body!)).toEqual({ on: false })
    // Still what it is, until the agent says otherwise.
    expect(switchOf('jira', 'A2').attributes('aria-checked')).toBe('true')
    expect(switchOf('jira', 'A2').attributes('aria-busy')).toBe('true')
    expect(switchOf('jira', 'A1').attributes('aria-busy')).toBeUndefined()
    await switchOf('jira', 'A2').trigger('click')
    expect(changes()).toHaveLength(1)

    await change(true, {
      jobs: [
        failed('AGENTS_FAILED', "Couldn't change agent-A2", {
          ...off,
          failures: [{ agent: 'A2', message: '<b>locked</b>' }],
        }),
      ],
    })
    expect(switchOf('jira', 'A2').attributes('aria-busy')).toBeUndefined()
    expect(switchOf('jira', 'A2').attributes('aria-checked')).toBe('true')
    const failure = agentIn('jira', 'A2').get('[data-test=plugin-failure]')
    expect(failure.get('p').text()).toBe("Couldn't change agent-A2: <b>locked</b>")
    expect(agentIn('jira', 'A1').find('[data-test=plugin-failure]').exists()).toBe(false)
    hub.jobs = []
    hub.plugins = [installed('jira', { agents: states('on', 'off') })]
    answerHub()
    failure.get<HTMLElement>('button').element.focus()
    await failure.get('button').trigger('click')
    await settle()
    // The button pressed is gone; the focus stays with its agent.
    expect(document.activeElement).toBe(agentIn('jira', 'A2').element)
    expect(sent(OFF)).toHaveLength(2)
    expect(JSON.parse(sent(OFF)[1]!.body!)).toEqual({ on: false })
    expect(switchOf('jira', 'A2').attributes('aria-checked')).toBe('false')
  })

  it('says why a switch was refused', async () => {
    await openPlugins({ plugins: [installed('jira')] })
    answer(switchKey('jira', 'A1'), error(500, 'INTERNAL', 'the core said'))
    await switchOf('jira', 'A1').trigger('click')
    await settle()
    expect(agentIn('jira', 'A1').get('[data-test=plugin-failure] p').text()).toBe(
      "Couldn't change agent-A1: the core said",
    )
    expect(switchOf('jira', 'A1').attributes('aria-checked')).toBe('true')
    const again = agentIn('jira', 'A1').get<HTMLElement>('[data-test=plugin-try-again]')
    answer(switchKey('jira', 'A1'), 'pending')
    again.element.focus()
    await again.trigger('click')
    await settle()
    expect(document.activeElement).toBe(agentIn('jira', 'A1').element)
    expect(sent(switchKey('jira', 'A1')).map((c) => c.body)).toEqual([
      '{"on":false}',
      '{"on":false}',
    ])
  })

  it('agents that cannot be switched', async () => {
    const agents = [
      agent('A1'),
      agent('A2', { available: false, reason: 'CLI not found.' }),
      agent('A3', { error: 'It timed out.' }),
      agent('A4'),
    ]
    await openPlugins({
      agents,
      plugins: [
        installed('jira', {
          agents: [
            { id: 'A1', state: 'cant_use' },
            { id: 'A2', state: 'unavailable' },
            { id: 'A3', state: 'unknown' },
            { id: 'A4', state: 'outside_on' },
          ],
        }),
        plugin('docs'),
      ],
    })
    const noteOf = (id: string) => agentIn('jira', id).get('[data-test=plugin-agent-note]').text()
    expect(noteOf('A1')).toBe("agent-A1 can't use this plugin's MCP server.")
    expect(noteOf('A2')).toBe("agent-A2 isn't available: CLI not found.")
    expect(noteOf('A3')).toBe("agent-A3 isn't available: It timed out.")
    expect(noteOf('A4')).toBe('agent-A4 · Installed outside the Hub · On')
    for (const id of ['A1', 'A2', 'A3']) expect(switchOf('jira', id).element.disabled).toBe(true)
    expect(agentIn('jira', 'A4').find('[role=switch]').exists()).toBe(false)
    expect(switchesIn('docs')).toHaveLength(0)
  })

  it('removes a plugin', async () => {
    await openPlugins({
      agents: two,
      plugins: [installed('jira', { agents: states('on', 'on') }), plugin('docs')],
    })
    const REMOVE = 'DELETE /api/plugins/installed/jira'
    await inside('jira', 'plugin-remove')
    expect(row('jira').get('[data-test=plugin-remove-text]').text()).toBe(
      'Remove "jira" from every agent on this computer?',
    )
    await inside('jira', 'plugin-cancel-remove')
    expect(row('jira').find('[data-test=plugin-remove-text]').exists()).toBe(false)
    expect(changes()).toEqual([])

    answer(REMOVE, accepted())
    const removing = { kind: 'remove', plugin: 'jira', marketplace: 'M1' } as const
    hub.jobs = [job({ ...removing, step: 'removing' })]
    answerHub()
    await inside('jira', 'plugin-remove')
    await inside('jira', 'plugin-confirm-remove')
    expect(sent(REMOVE)).toHaveLength(1)
    expect(row('jira').get('[data-test=plugin-remove]').text()).toBe('Removing…')
    for (const one of switchesIn('jira')) expect(one.attributes('disabled')).toBeDefined()

    await change(true, {
      plugins: [installed('jira', { agents: states('off', 'on') }), plugin('docs')],
      jobs: [
        failed('AGENTS_FAILED', '', { ...removing, failures: [{ agent: 'A2', message: 'busy' }] }),
      ],
    })
    expect(row('jira').get('[data-test=plugin-failure] p').text()).toBe(
      "Couldn't change agent-A2: busy",
    )
    hub.jobs = []
    hub.plugins = [plugin('jira', { agents: states('off', 'off') }), plugin('docs')]
    answerHub()
    await inside('jira', 'plugin-try-again')
    expect(sent(REMOVE)).toHaveLength(2)
    expect(rowNames()).toEqual(['jira', 'docs'])
    expect(canInstall('jira')).toBe(true)
  })

  describe('tries the failed agents again', () => {
    const mine = { plugin: 'jira', marketplace: 'M1' }

    it('turning it on where that failed', async () => {
      const failures = [
        { agent: 'A1', message: 'first' },
        { agent: 'A2', message: 'second' },
      ]
      await openPlugins({
        agents: [...two, agent('A3')],
        plugins: [
          installed('jira', { agents: [...states('off', 'off'), { id: 'A3', state: 'on' }] }),
        ],
        jobs: [failed('AGENTS_FAILED', '', { ...mine, failures })],
      })
      expect(row('jira').get('[data-test=plugin-failure] p').text().split('\n')).toEqual([
        "Couldn't change agent-A1: first",
        "Couldn't change agent-A2: second",
      ])
      expect(row('jira').findAll('[data-test=plugin-try-again]')).toHaveLength(1)
      answer(switchKey('jira', 'A1'), accepted('J2'))
      answer(switchKey('jira', 'A2'), accepted('J3'))
      hub.jobs = [
        job({ ...mine, id: 'J2', kind: 'turn_on', agent: 'A1', step: 'changing' }),
        job({ ...mine, id: 'J3', kind: 'turn_on', agent: 'A2', state: 'waiting' }),
      ]
      answerHub()
      await inside('jira', 'plugin-try-again')
      expect(changes().map((c) => [`${c.method} ${c.path}`, c.body])).toEqual([
        [switchKey('jira', 'A1'), '{"on":true}'],
        [switchKey('jira', 'A2'), '{"on":true}'],
      ])
      expect(has('plugin-failure')).toBe(false)
      expect(switchesIn('jira').map((s) => s.attributes('aria-busy'))).toEqual([
        'true',
        'true',
        undefined,
      ])
    })

    it('installing again what was not installed', async () => {
      await openPlugins({
        plugins: [plugin('jira', { install: 'unchecked' })],
        jobs: [failed('DOWNLOAD_FAILED', 'fatal: no', mine)],
      })
      expect(row('jira').get('[data-test=plugin-failure] p').text()).toBe(
        texts.pluginDownloadFailed('this computer'),
      )
      expect(row('jira').get('[data-test=plugin-failure-detail]').text()).toBe('fatal: no')
      answer(INSTALL, accepted())
      hub.jobs = [job({ ...mine, step: 'downloading' })]
      answerHub()
      await inside('jira', 'plugin-try-again')
      expect(sent(INSTALL)).toHaveLength(1)
      expect(has('plugin-failure')).toBe(false)
      expect(install('jira').text()).toBe('Downloading…')
    })

    it('and says why that was refused, not what failed before', async () => {
      await openPlugins({
        plugins: [plugin('jira')],
        jobs: [failed('DOWNLOAD_FAILED', 'fatal: no', mine)],
      })
      answer(INSTALL, error(500, 'INTERNAL', 'the core said'))
      await inside('jira', 'plugin-try-again')
      expect(row('jira').findAll('[data-test=plugin-failure]')).toHaveLength(1)
      expect(row('jira').get('[data-test=plugin-failure] p').text()).toBe('the core said')
      await inside('jira', 'plugin-try-again')
      expect(sent(INSTALL)).toHaveLength(2)
    })

    it('removing again when that was refused, whatever failed before', async () => {
      const failures = [{ agent: 'A1', message: 'first' }]
      await openPlugins({
        plugins: [installed('jira', { agents: [{ id: 'A1', state: 'off' }] })],
        jobs: [failed('AGENTS_FAILED', '', { ...mine, failures })],
      })
      const REMOVE = 'DELETE /api/plugins/installed/jira'
      answer(REMOVE, error(424, 'MACHINE_UNREACHABLE', 'the core said'), accepted())
      await inside('jira', 'plugin-remove')
      await inside('jira', 'plugin-confirm-remove')
      expect(row('jira').get('[data-test=plugin-failure] p').text()).toBe('the core said')
      hub.jobs = [job({ ...mine, kind: 'remove', step: 'removing' })]
      answerHub()
      await inside('jira', 'plugin-try-again')
      expect(changes().map((c) => `${c.method} ${c.path}`)).toEqual([REMOVE, REMOVE])
      expect(has('plugin-failure')).toBe(false)
    })

    it('not when it was installed and no agent failed', async () => {
      await openPlugins({ plugins: [installed('jira')], jobs: [failed('TIMED_OUT', '', mine)] })
      expect(row('jira').get('[data-test=plugin-failure]').text()).toBe(
        'It took longer than 5 minutes. Try again.',
      )
      expect(has('plugin-try-again')).toBe(false)
    })
  })

  it('opened while something goes on', async () => {
    const mine = { plugin: 'JIRA', marketplace: 'M1' }
    await openPlugins({
      agents: two,
      plugins: [plugin('jira'), installed('docs', { agents: states('on', 'off') })],
      jobs: [
        job({ ...mine, step: 'installing' }),
        job({ id: 'J2', kind: 'turn_on', plugin: 'docs', marketplace: 'M1', agent: 'A2', state: 'waiting' }),
      ],
    })
    expect(install('jira').text()).toBe('Installing…')
    expect(switchOf('docs', 'A2').attributes('aria-busy')).toBe('true')
    // The core started again: the jobs are gone.
    hub.jobs = []
    answerHub()
    lastSocket().serverSend({ type: 'resync', seq: 1, session: null, data: {} })
    await settle()
    expect(install('jira').text()).toBe('Install')
    expect(canInstall('jira')).toBe(true)
    expect(switchOf('docs', 'A2').attributes('aria-busy')).toBeUndefined()
  })
})

describe('other machines', () => {
  const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
    id,
    name: `box-${id}`,
    target: `wc@${id}`,
    os: 'linux',
    state: 'connected',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.14.0',
    remoteApi: 1,
    features: ['files', 'plugins'],
    ...over,
  })
  const remote = (id: string) => `/api/machines/${id}/api`
  const asked = (id: string) => calls.filter((c) => c.path.startsWith(`${remote(id)}/plugins`))

  async function openWith(...machines: MachineView[]) {
    answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
    for (const { id } of machines) {
      const sessions = { sessions: [], seq: 0, run: `R-${id}` }
      answer(`GET ${remote(id)}/sessions`, { status: 200, body: sessions })
      answer(`GET ${remote(id)}/agents`, { status: 200, body: { agents: [] } })
      answer(`GET ${remote(id)}/quotas`, { status: 200, body: { seq: 0, quotas: [] } })
    }
    await openPlugins({ plugins: [plugin('here')] })
  }
  const picker = () => dialog().find<HTMLElement>('#plugins-machine')
  async function pick(name: string) {
    await picker().trigger('click')
    await settle()
    const option = dialog()
      .findAll('[role=option]')
      .find((o) => o.text().includes(name))
    await option!.trigger('mousedown')
    await settle()
  }

  it('picks a machine: only when there is another one', async () => {
    await openWith()
    expect(picker().exists()).toBe(false)
  })

  it('picks a machine', async () => {
    await openWith(machine('a'), machine('b'))
    expect(picker().text()).toBe('This computer')
    expect(rowNames()).toEqual(['here'])
    const slow = later()
    answer(`GET ${remote('a')}/plugins`, slow.reply)
    await pick('box-a')
    expect(rowNames()).toEqual([])
    expect(has('plugins-loading')).toBe(true)
    // The picker is the same one, with the focus.
    expect(document.activeElement).toBe(picker().element)

    hub.plugins = [installed('there')]
    answer(`GET ${remote('b')}/plugins`, listed())
    await pick('box-b')
    expect(rowNames()).toEqual(['there'])
    slow.give({ status: 200, body: { ...hub, plugins: [plugin('late')] } })
    await settle()
    expect(rowNames()).toEqual(['there'])

    await inside('there', 'plugin-remove')
    expect(row('there').get('[data-test=plugin-remove-text]').text()).toBe(
      'Remove "there" from every agent on box-b?',
    )
    answer(`DELETE ${remote('b')}/plugins/installed/there`, accepted())
    answer(`GET ${remote('b')}/plugins/jobs`, {
      status: 200,
      body: { jobs: [job({ kind: 'remove', plugin: 'there', marketplace: 'M1' })] },
    })
    await inside('there', 'plugin-confirm-remove')
    expect(sent(`DELETE ${remote('b')}/plugins/installed/there`)).toHaveLength(1)
    expect(changes()).toEqual([])
  })

  it("a project's own setting: said where the Hub knows it", async () => {
    await openWith(machine('a', { features: ['plugins', 'project-plugins'] }), machine('b'))
    const said = 'A project can have its own setting: type /plugins in a conversation.'
    expect(textOf('plugins-per-project')).toBe(said)
    for (const id of ['a', 'b']) answer(`GET ${remote(id)}/plugins`, listed())
    await pick('box-a')
    expect(textOf('plugins-per-project')).toBe(said)
    await pick('box-b')
    expect(has('plugins-when')).toBe(true)
    expect(has('plugins-per-project')).toBe(false)
  })

  it.each<[string, Partial<MachineView>, string]>([
    [
      'offline',
      { state: 'offline', reason: 'unreachable' },
      'box-a is offline. Reconnect it in Machines.',
    ],
    [
      'another API',
      { compatible: false, remoteVersion: '0.2.0' },
      "Version doesn't match: this Hub 0.8.0, the machine 0.2.0",
    ],
    [
      'no plugins feature',
      { features: ['files'], remoteVersion: '0.13.0' },
      'box-a runs Hub 0.13.0. Update it in Machines to manage its plugins.',
    ],
    [
      'no features at all',
      { features: undefined, remoteVersion: '0.5.0' },
      'box-a runs Hub 0.5.0. Update it in Machines to manage its plugins.',
    ],
  ])('a machine that cannot be read: %s', async (_, over, why) => {
    await openWith(machine('a', over))
    await pick('box-a')
    expect(textOf('plugins-notice')).toBe(why)
    expect(has('plugin-manager')).toBe(false)
    expect(has('no-marketplaces')).toBe(false)
    expect(asked('a')).toEqual([])

    // Read by itself once it can be.
    hub.plugins = [plugin('there')]
    answer(`GET ${remote('a')}/plugins`, listed())
    lastSocket().serverSend({
      machine: 'local',
      seq: ++seq,
      type: 'machine.state',
      session: null,
      data: machine('a'),
    })
    await settle()
    expect(has('plugins-notice')).toBe(false)
    expect(rowNames()).toEqual(['there'])
  })

  it('a machine that cannot be read: it does not know the route', async () => {
    await openWith(machine('a', { remoteVersion: '0.13.0' }))
    answer(`GET ${remote('a')}/plugins`, error(404, 'NOT_FOUND', 'Not found.'))
    await pick('box-a')
    expect(textOf('plugins-outdated')).toBe(
      'box-a runs Hub 0.13.0. Update it in Machines to manage its plugins.',
    )
    expect(has('no-marketplaces')).toBe(false)
    expect(has('marketplace-form')).toBe(false)
  })

  it('goes back to this computer when the machine is removed', async () => {
    await openWith(machine('a'))
    answer(`GET ${remote('a')}/plugins`, listed())
    await pick('box-a')
    lastSocket().serverSend({
      machine: 'local',
      seq: ++seq,
      type: 'machine.removed',
      session: null,
      data: { id: 'a' },
    })
    await settle()
    expect(picker().exists()).toBe(false)
    expect(rowNames()).toEqual(['here'])
  })
})
