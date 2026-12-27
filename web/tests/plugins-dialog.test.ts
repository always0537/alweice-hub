// The plugins page (PRD-53, PRD-64): marketplaces, and the plugins they offer to the agents.
import { describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import { texts } from '../src/texts'
import { ui } from '../src/ui'
import { answer, calls, error, lastSocket, later, openSection, settle, setScreenWidth, wrapper } from './harness'
import {
  accepted,
  agent,
  answerHub,
  asked,
  canInstall,
  change,
  changes,
  dialog,
  event,
  failed,
  goTo,
  has,
  type Hub,
  hub,
  inRow,
  inside,
  install,
  installed,
  isOff,
  job,
  LIST,
  machine,
  market,
  marketRow,
  noteOf,
  notesOf,
  openPlugins,
  openWith,
  pick,
  picker,
  plugin,
  press,
  remote,
  row,
  rowNames,
  sent,
  start,
  states,
  switchesIn,
  switchOf,
  textOf,
  two,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const ADD = 'POST /api/plugins/marketplaces'

describe('the plugins dialog', () => {
  it('the sidebar opens it', async () => {
    setScreenWidth(320)
    answerHub()
    await start()
    ui.drawer = true
    await openSection('plugins')
    expect(ui.drawer).toBe(false)
    expect([ui.dialog, ui.section]).toEqual(['settings', 'plugins'])
    expect(wrapper.findAll('[role=dialog]')).toHaveLength(1)
    expect(textOf('settings-heading')).toBe('Plugins')
    expect(textOf('plugins-trust')).toBe(texts.pluginsTrust)
    expect(textOf('plugins-when')).toBe(texts.pluginsWhen)
  })

  it('what it shows without a list', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const first = later()
    await start()
    answer(LIST, first.reply)
    await openSection('plugins')
    expect(has('plugins-loading')).toBe(false)
    vi.advanceTimersByTime(299)
    await settle()
    expect(has('plugins-loading')).toBe(false)
    vi.advanceTimersByTime(1)
    await settle()
    expect(textOf('plugins-loading')).toBe('Loading plugins…')
    first.give(error(500, 'INTERNAL', 'Something went wrong; see logs/core.log.'))
    await settle()
    vi.useRealTimers()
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
        installed('bare', { skills: null }),
      ],
    })
    const facts = (name: string) => inRow(name, 'plugin-facts')
    const contents = (name: string) => inRow(name, 'plugin-contents')
    expect([facts('linear'), contents('linear')]).toEqual([
      ['market-M1 · 2.0.0'],
      ['1 skill · 1 MCP server'],
    ])
    expect([facts('jira'), contents('jira')]).toEqual([['market-M1 · 1.12.1'], ['5 skills']])
    expect([facts('docs'), contents('docs')]).toEqual([['market-M1'], []])
    // Words from outside are text, not HTML.
    expect(inRow('jira', 'plugin-description')).toEqual(['Reads <b>tickets</b>'])
    expect(install('linear').exists()).toBe(false)
    expect(row('jira').get('[data-test=info-tip]').attributes('aria-label')).toBe('About jira')
    // Only where there is something to say.
    expect(row('bare').find('[data-test=info-tip]').exists()).toBe(false)
    expect(inRow('jira', 'plugin-name')).toEqual(['jira'])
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

  it('a long description is all there, and searched whole', async () => {
    const long = `${'word '.repeat(339)}last.`
    await openPlugins({ plugins: [plugin('jira', { description: long }), plugin('docs')] })
    expect(inRow('jira', 'plugin-description')).toEqual([long])
    await dialog().get('[data-test=plugin-search]').setValue('LAST.')
    expect(rowNames()).toEqual(['jira'])
  })
})

describe('marketplaces', () => {
  const field = () => dialog().get<HTMLInputElement>('[data-test=marketplace-url]')
  async function add(url: string) {
    await field().setValue(url)
    await dialog().get('[data-test=marketplace-form]').trigger('submit')
    await settle()
  }
  const button = () => dialog().get('[data-test=marketplaces-button]')
  const isShown = () => {
    const shown = dialog().get('[data-test=marketplaces]').isVisible()
    expect(button().attributes('aria-expanded')).toBe(String(shown))
    return shown
  }

  it('are behind a button that says how many', async () => {
    await openPlugins({ marketplaces: [market('M1'), market('M2')] })
    expect(button().text()).toBe('Marketplaces (2)')
    expect(button().attributes('aria-controls')).toBe(
      dialog().get('[data-test=marketplaces]').attributes('id'),
    )
    expect(isShown()).toBe(false)
    await press('marketplaces-button')
    expect(isShown()).toBe(true)
    // Adding one comes after them.
    const last = marketRow('M2').element
    expect(last.compareDocumentPosition(field().element)).toBe(Node.DOCUMENT_POSITION_FOLLOWING)
    await field().setValue('x/qa')
    await press('marketplaces-button')
    expect(isShown()).toBe(false)
    await press('marketplaces-button')
    expect(field().element.value).toBe('x/qa')
  })

  it('show by themselves when there is none at first', async () => {
    await openPlugins({ marketplaces: [] })
    expect(button().text()).toBe('Marketplaces (0)')
    expect(isShown()).toBe(true)
    expect(textOf('no-marketplaces')).toBe('No marketplaces yet. Add one to see its plugins.')
    await change(true, { marketplaces: [market('M1')] })
    expect(isShown()).toBe(true)
    await press('marketplaces-button')
    await change(true, { marketplaces: [] })
    expect(isShown()).toBe(false)
  })

  it.each<[string, Partial<Hub>, boolean]>([
    ['nothing', {}, false],
    ['one that cannot be read', { marketplaces: [market('M1', { error: 'broken' })] }, true],
    ['a check', { checks: [{ marketplace: 'M1', checking: false, error: 'fatal: no' }] }, true],
    [
      'a check that goes on',
      { checks: [{ marketplace: 'M1', checking: true, error: null }] },
      false,
    ],
    ['a refresh', { jobs: [failed('TIMED_OUT', '', { kind: 'refresh', marketplace: 'M1' })] }, true],
    ['adding one', { jobs: [failed('TIMED_OUT', '', { kind: 'add_marketplace', url: 'x' })] }, true],
    [
      'a plugin',
      { plugins: [plugin('jira')], jobs: [failed('TIMED_OUT', '', { plugin: 'jira', marketplace: 'M1' })] },
      false,
    ],
    ['no Git', { git: false }, true],
  ])('say on the button that something is wrong: %s', async (_, over, isWrong) => {
    await openPlugins(over)
    expect(isShown()).toBe(false)
    expect(button().text().split(/\s{2,}/)).toEqual([
      'Marketplaces (1)',
      ...(isWrong ? ['Problem'] : []),
    ])
  })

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
    await openSection('plugins')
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
    await press('marketplaces-button')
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
describe('changing plugins', () => {
  it('installs a plugin', async () => {
    await openPlugins({ plugins: [installed('docs'), plugin('jira'), plugin('linear')] })
    await goTo('not-installed')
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
    await openSection('plugins')
    expect(rowNames()).toEqual(['docs', 'linear', 'jira'])
  })

  it('no agent to install in: found out by the core', async () => {
    await openPlugins({ plugins: [plugin('jira')] })
    answer(INSTALL, error(409, 'NO_AGENTS', 'No agent can take this plugin.'))
    hub.agents = [agent('A1', { available: false, reason: 'CLI not found.' })]
    answerHub()
    calls.length = 0
    await inside('jira', 'plugin-install')
    expect(sent(LIST)).toHaveLength(1)
    expect(inRow('jira', 'plugin-why')).toEqual(['None of your agents can use this plugin now.'])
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
    // What was asked for, until the agent says otherwise.
    expect(switchOf('jira', 'A2').attributes('aria-checked')).toBe('false')
    expect(switchOf('jira', 'A2').attributes('aria-busy')).toBe('true')
    expect(switchOf('jira', 'A1').attributes('aria-busy')).toBeUndefined()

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
    const failure = noteOf('jira', 'A2', 'plugin-failure')
    expect(failure.get('p').text()).toBe("Couldn't change agent-A2: <b>locked</b>")
    expect(notesOf('jira', 'A1')).toHaveLength(0)
    answer(OFF, accepted('J2'))
    hub.jobs = []
    hub.plugins = [installed('jira', { agents: states('on', 'off') })]
    answerHub()
    failure.get<HTMLElement>('button').element.focus()
    await failure.get('button').trigger('click')
    await settle()
    // The button pressed is gone; the focus stays in the row.
    expect(document.activeElement).toBe(row('jira').element)
    expect(sent(OFF)).toHaveLength(2)
    expect(JSON.parse(sent(OFF)[1]!.body!)).toEqual({ on: false })
    expect(switchOf('jira', 'A2').attributes('aria-checked')).toBe('false')
  })

  it('says why a switch was refused', async () => {
    await openPlugins({ plugins: [installed('jira')] })
    answer(switchKey('jira', 'A1'), error(500, 'INTERNAL', 'the core said'))
    await switchOf('jira', 'A1').trigger('click')
    await settle()
    expect(noteOf('jira', 'A1', 'plugin-failure').get('p').text()).toBe(
      "Couldn't change agent-A1: the core said",
    )
    expect(switchOf('jira', 'A1').attributes('aria-checked')).toBe('true')
    const again = noteOf('jira', 'A1', 'plugin-try-again')
    answer(switchKey('jira', 'A1'), 'pending')
    again.element.focus()
    await again.trigger('click')
    await settle()
    expect(document.activeElement).toBe(row('jira').element)
    expect(sent(switchKey('jira', 'A1')).map((c) => c.body)).toEqual([
      '{"on":false}',
      '{"on":false}',
    ])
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
    expect(document.activeElement?.getAttribute('data-test')).toBe('plugin-cancel-remove')
    await inside('jira', 'plugin-cancel-remove')
    expect(document.activeElement).toBe(row('jira').get('[data-test=plugin-remove]').element)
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
    for (const one of switchesIn('jira')) expect(isOff(one)).toBe(true)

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
    hub.plugins = [plugin('jira', { agents: states('unknown', 'unknown') }), plugin('docs')]
    answerHub()
    await inside('jira', 'plugin-try-again')
    expect(sent(REMOVE)).toHaveLength(2)
    expect(rowNames()).toEqual(['jira', 'docs'])
    expect(canInstall('jira')).toBe(true)
  })

  describe('a removal that did not work everywhere', () => {
    const REMOVE = 'DELETE /api/plugins/installed/jira'
    const why = "Couldn't remove it from every agent."
    const left = (error: string | null) =>
      installed('jira', {
        agents: states('on', 'on'),
        removing: { error },
        update: { version: '2.0.0', blocked: null, extras: [], addsMcpServers: 0 },
      })
    const removing = { kind: 'remove', plugin: 'jira', marketplace: 'M1' } as const

    it.each([
      ['agent-A2: <b>busy</b>', `${why} agent-A2: <b>busy</b>`],
      [null, why],
    ])('can only be kept or tried again: %s', async (error, said) => {
      const failures = [{ agent: 'A2', message: '<b>busy</b>' }]
      await openPlugins({
        agents: two,
        plugins: [left(error), installed('docs')],
        // Said once.
        jobs: [failed('AGENTS_FAILED', '', { ...removing, failures })],
      })
      expect(textOf('plugins-tab-installed')).toBe('Installed (2)')
      expect(row('jira').get('[data-test=plugin-half-removed] p').text()).toBe(said)
      expect(row('jira').findAll('[role=alert]')).toHaveLength(1)
      expect(switchesIn('jira')).toEqual([])
      for (const test of ['plugin-agents', 'plugin-update', 'plugin-remove']) {
        expect(inRow('jira', test)).toEqual([])
      }
      expect(inRow('jira', 'plugin-install')).toEqual(['Install'])
    })

    it('is not updated with the others', async () => {
      const { update } = left(null)
      const others = ['docs', 'chat'].map((name) => installed(name, { update }))
      await openPlugins({ agents: two, plugins: [left('no'), ...others] })
      expect(textOf('plugin-update-all')).toBe('Update all (2)')
    })

    it('tries again without asking', async () => {
      await openPlugins({ agents: two, plugins: [left('no')] })
      answer(REMOVE, accepted())
      hub.jobs = [job({ ...removing, step: 'removing' })]
      hub.plugins = [left(null)]
      answerHub()
      await inside('jira', 'plugin-try-again')
      expect(changes().map((c) => `${c.method} ${c.path}`)).toEqual([REMOVE])
      expect(has('plugin-remove-text')).toBe(false)
      expect(has('plugin-half-removed')).toBe(false)
      expect(inRow('jira', 'plugin-remove')).toEqual(['Removing…'])
      for (const one of switchesIn('jira')) expect(isOff(one)).toBe(true)
      expect(isOff(row('jira').get('[data-test=plugin-update]'))).toBe(true)
      // The trash is where that is said.
      expect(row('jira').find('[data-test=plugin-remove] svg').exists()).toBe(false)
    })

    it('is kept with Install', async () => {
      await openPlugins({ agents: two, plugins: [left('no')] })
      answer(INSTALL, accepted())
      hub.plugins = [installed('jira', { agents: states('on', 'on') })]
      answerHub()
      await inside('jira', 'plugin-install')
      expect(changes().map((c) => [`${c.method} ${c.path}`, JSON.parse(c.body!)])).toEqual([
        [INSTALL, { marketplace: 'M1', plugin: 'jira' }],
      ])
      expect(has('plugin-half-removed')).toBe(false)
      expect(switchesIn('jira')).toHaveLength(2)
    })

    it.each([
      ['plugin-install', INSTALL, 1],
      ['plugin-try-again', REMOVE, 0],
    ])('says why the core refused it: %s', async (test, key, retries) => {
      await openPlugins({ agents: two, plugins: [left('no')] })
      answer(key, error(500, 'INTERNAL', 'the core said'))
      await inside('jira', test)
      expect(has('plugin-half-removed')).toBe(true)
      const failure = row('jira').get('[data-test=plugin-failure]')
      expect(failure.get('p').text()).toBe('the core said')
      expect(failure.findAll('button')).toHaveLength(retries)
    })

    it('found out when something else is asked for', async () => {
      await openPlugins({ agents: two, plugins: [installed('jira', { agents: states('on', 'on') })] })
      answer(switchKey('jira', 'A1'), error(409, 'PLUGIN_REMOVING', 'core'))
      hub.plugins = [left('no')]
      answerHub()
      await switchOf('jira', 'A1').trigger('click')
      await settle()
      expect(row('jira').get('[data-test=plugin-half-removed] p').text()).toBe(`${why} no`)
      expect(has('plugin-failure')).toBe(false)
    })
  })

  it('waits with removing for a change that goes on', async () => {
    const REMOVE = 'DELETE /api/plugins/installed/jira'
    await openPlugins({ plugins: [installed('jira')] })
    await inside('jira', 'plugin-remove')
    await change(false, { jobs: [job({ kind: 'update', plugin: 'jira', marketplace: 'M1' })] })
    const yes = () => row('jira').get('[data-test=plugin-confirm-remove]')
    expect(isOff(yes())).toBe(true)
    await inside('jira', 'plugin-confirm-remove')
    expect(has('plugin-remove-text')).toBe(true)
    expect(changes()).toEqual([])

    await change(true, { jobs: [] })
    expect(isOff(yes())).toBe(false)
    answer(REMOVE, 'pending')
    await inside('jira', 'plugin-confirm-remove')
    expect(sent(REMOVE)).toHaveLength(1)
    expect(has('plugin-remove-text')).toBe(false)
    expect(inRow('jira', 'plugin-remove')).toEqual(['Waiting…'])
    expect(document.activeElement).toBe(row('jira').get('[data-test=plugin-remove]').element)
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
          installed('jira', { agents: states('off', 'off', 'on') }),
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
        plugins: [installed('jira', { agents: states('off') })],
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
  it('picks a machine: only when there is another one', async () => {
    await openWith()
    expect(picker().exists()).toBe(false)
  })

  it('picks a machine', async () => {
    await openWith(machine('a'), machine('b'))
    expect(picker().text()).toBe('This computer')
    expect(rowNames()).toEqual(['here'])
    const slow = later()
    answer(`GET ${remote('a')}/plugins/hub`, slow.reply)
    await pick('box-a')
    expect(rowNames()).toEqual([])
    expect(textOf('plugins-tab-installed')).toBe('Installed')
    // The picker is the same one, with the focus.
    expect(document.activeElement).toBe(picker().element)

    hub.plugins = [installed('there')]
    answerHub('b')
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
    await openWith(machine('a', { features: ['plugins', 'plugin-settings', 'project-plugins'] }), machine('b'))
    const said = 'A project can have its own setting: type /plugins in a conversation.'
    expect(textOf('plugins-per-project')).toBe(said)
    for (const id of ['a', 'b']) answerHub(id)
    await pick('box-a')
    expect(textOf('plugins-per-project')).toBe(said)
    await pick('box-b')
    expect(has('plugins-when')).toBe(true)
    expect(has('plugins-per-project')).toBe(false)
  })

  it("a project's own setting: where to choose one, once there is one", async () => {
    const projects = [{ key: 'p', name: 'hub', root: '/w/hub', set: {}, problems: {} }]
    await openPlugins({ projects })
    expect(textOf('plugins-per-project')).toBe(
      'A project can have its own setting: choose the project above the tabs, or type /plugins in a conversation.',
    )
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
      'an older Hub, which only knows plugins',
      { features: ['files', 'plugins', 'plugin-updates'], remoteVersion: '0.13.0' },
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
    answerHub('a')
    await event('machine.state', machine('a'))
    expect(has('plugins-notice')).toBe(false)
    expect(rowNames()).toEqual(['there'])
  })

  it('a machine that cannot be read: it does not know the route', async () => {
    await openWith(machine('a', { remoteVersion: '0.13.0' }))
    answer(`GET ${remote('a')}/plugins/hub`, error(404, 'NOT_FOUND', 'Not found.'))
    await pick('box-a')
    expect(textOf('plugins-outdated')).toBe(
      'box-a runs Hub 0.13.0. Update it in Machines to manage its plugins.',
    )
    expect(has('no-marketplaces')).toBe(false)
    expect(has('marketplace-form')).toBe(false)
  })

  it('goes back to this computer when the machine is removed', async () => {
    await openWith(machine('a'))
    answerHub('a')
    await pick('box-a')
    await event('machine.removed', { id: 'a' })
    expect(picker().exists()).toBe(false)
    expect(rowNames()).toEqual(['here'])
  })
})
