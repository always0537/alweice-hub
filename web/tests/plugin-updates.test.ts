// The plugins dialog (PRD-55): looking for newer plugins, updating them, and agents that are behind.
import { describe, expect, it } from 'vitest'
import type { MachineView } from '../src/api'
import type { Installable, Plugin, PluginJob, PluginUpdate } from '../src/plugins'
import { texts } from '../src/texts'
import { answer, calls, error, later, settle } from './harness'
import {
  accepted,
  answerHub,
  change,
  changes,
  dialog,
  failed,
  has,
  hub,
  inRow,
  inside,
  installed,
  job,
  listed,
  machine,
  market,
  marketRow,
  openPlugins,
  openWith,
  pick,
  plugin,
  press,
  remote,
  row,
  rowNames,
  sent,
  states,
  switchesIn,
  textOf,
  two,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const CHECK = 'POST /api/plugins/check'
const FEATURES = ['files', 'plugins', 'plugin-updates']
const newer = (id: string, over: Partial<MachineView> = {}) =>
  machine(id, { features: FEATURES, ...over })

describe('looking for newer plugins', () => {
  it('asks for a check when it opens', async () => {
    await openWith(newer('a'), machine('b'))
    expect(sent(CHECK).map((c) => c.body)).toEqual(['{}'])
    for (const id of ['a', 'b']) answer(`GET ${remote(id)}/plugins`, listed())
    await pick('box-a')
    expect(sent(`POST ${remote('a')}/plugins/check`)).toHaveLength(1)
    await pick('box-b')
    expect(sent(`POST ${remote('b')}/plugins/check`)).toEqual([])
    await pick('This computer')
    expect(sent(CHECK)).toHaveLength(2)

    await change(true)
    await change(false)
    expect(sent(CHECK)).toHaveLength(2)
    await dialog().get('button[aria-label=Close]').trigger('click')
    await press('plugins')
    expect(sent(CHECK)).toHaveLength(3)
  })

  it('asks for a check when it opens: nothing waits for the answer', async () => {
    const check = later()
    answer(CHECK, check.reply)
    await openPlugins({ plugins: [plugin('jira')] })
    expect(rowNames()).toEqual(['jira'])
    answer('POST /api/plugins/installed', 'pending')
    await inside('jira', 'plugin-install')
    expect(row('jira').get('[data-test=plugin-install]').text()).toBe('Waiting…')

    check.give(error(500, 'INTERNAL', 'the core said'))
    await settle()
    expect(rowNames()).toEqual(['jira'])
    expect(has('plugin-failure')).toBe(false)
    expect(has('plugins-error')).toBe(false)
    expect(dialog().text()).not.toContain('the core said')
    expect(calls.filter((c) => c.path === '/api/plugins/check')).toHaveLength(1)
  })

  it('what a marketplace says', async () => {
    const refreshedAt = new Date(Date.now() - 5 * 60_000 - 1000).toISOString()
    const checks = [{ marketplace: 'M1', checking: true, error: null }]
    await openPlugins({
      marketplaces: [market('M1', { refreshedAt }), market('M2', { refreshedAt })],
      checks,
    })
    const checked = (id: string) => marketRow(id).get('[data-test=marketplace-checked]').text()
    const why = (id: string) => marketRow(id).find('[data-test=marketplace-check-error]')
    expect([checked('M1'), checked('M2')]).toEqual(['Checking for updates…', 'Checked 5m ago'])
    expect(why('M1').exists()).toBe(false)

    await change(false, {
      checks: [{ marketplace: 'M1', checking: false, error: 'fatal: <b>no</b>' }],
    })
    expect(checked('M1')).toBe('Checked 5m ago')
    expect(why('M1').text()).toBe("Couldn't check for updates: fatal: <b>no</b>")
    expect(why('M2').exists()).toBe(false)
  })

  it('a Hub that cannot update plugins', async () => {
    await openWith(newer('a'), machine('b'))
    expect(has('plugins-need-newer-hub')).toBe(false)
    for (const id of ['a', 'b']) answer(`GET ${remote(id)}/plugins`, listed())
    await pick('box-a')
    expect(has('plugins-need-newer-hub')).toBe(false)
    expect(has('marketplace-checked')).toBe(true)
    await pick('box-b')
    expect(textOf('plugins-need-newer-hub')).toBe(
      'Update the Hub on box-b in Machines to update or move plugins.',
    )
    expect(rowNames()).toEqual(['here'])
    expect(has('marketplace-checked')).toBe(false)
  })
})

const UPDATE = 'POST /api/plugins/installed/jira/update'
const update = (over: Partial<PluginUpdate> = {}): PluginUpdate => ({
  version: '1.13.0',
  blocked: null,
  extras: [],
  addsMcpServers: 0,
  ...over,
})
/** Installed, with a newer one. */
const behind = (name: string, over: Partial<Plugin> = {}) =>
  installed(name, { version: '1.12.1', update: update(), ...over })
const updating = (over: Partial<PluginJob> = {}) =>
  job({ kind: 'update', plugin: 'jira', marketplace: 'M1', step: 'updating', ...over })
const button = (name: string) => row(name).find<HTMLElement>('[data-test=plugin-update]')
const failureIn = (name: string) => inRow(name, 'plugin-failure').join('|')

describe('updating plugins', () => {
  it('a newer version', async () => {
    await openPlugins({
      plugins: [
        behind('jira', { update: update({ addsMcpServers: 1 }) }),
        behind('same', { update: update({ version: '1.12.1', addsMcpServers: 2 }) }),
        behind('unsaid', { version: null }),
        behind('untold', { update: update({ version: null }) }),
        installed('current', { update: null }),
      ],
    })
    expect(inRow('jira', 'plugin-newer')).toEqual(['Update available: 1.12.1 → 1.13.0'])
    expect(inRow('jira', 'plugin-newer-mcp')).toEqual(['The new version adds 1 MCP server.'])
    expect(inRow('same', 'plugin-newer-mcp')).toEqual(['The new version adds 2 MCP servers.'])
    expect(inRow('unsaid', 'plugin-newer-mcp')).toEqual([])
    for (const name of ['same', 'unsaid', 'untold']) {
      expect(inRow(name, 'plugin-newer')).toEqual(['Update available'])
    }
    for (const name of ['jira', 'same', 'unsaid', 'untold']) {
      expect(button(name).text()).toBe('Update')
    }
    expect(inRow('current', 'plugin-newer')).toEqual([])
    expect(button('current').exists()).toBe(false)
  })

  it.each<[Installable, string]>([
    ['extras', 'it also has hooks.'],
    ['settings', 'it needs settings.'],
    ['dependencies', 'it needs other plugins.'],
    ['empty', 'it has no skills or MCP servers.'],
    ['source', "this source type isn't supported."],
    ['unreadable', "couldn't read this plugin."],
  ])('a newer version that cannot be installed: %s', async (blocked, why) => {
    const extras = blocked === 'extras' ? ['hooks'] : []
    await openPlugins({
      plugins: [behind('jira', { update: update({ blocked, extras, addsMcpServers: 1 }) })],
    })
    expect(inRow('jira', 'plugin-newer')).toEqual([`A newer version can't be installed: ${why}`])
    expect(inRow('jira', 'plugin-newer-mcp')).toEqual([])
    expect(button('jira').exists()).toBe(false)
  })

  it('a newer version that cannot be installed: nobody could look for one', async () => {
    await openPlugins({
      plugins: [installed('jira', { update: null, updateError: 'fatal: <b>no</b>' })],
    })
    expect(inRow('jira', 'plugin-update-error')).toEqual([
      "Couldn't check for updates: fatal: <b>no</b>",
    ])
    expect(button('jira').exists()).toBe(false)
  })

  it('updates a plugin', async () => {
    await openPlugins({
      agents: two,
      plugins: [behind('jira', { agents: states('on', 'off') }), behind('docs')],
    })
    const asked = later()
    answer(UPDATE, asked.reply)
    button('jira').element.focus()
    await inside('jira', 'plugin-update')
    await inside('jira', 'plugin-update')
    expect(changes().map((c) => [`${c.method} ${c.path}`, c.body])).toEqual([[UPDATE, '{}']])
    expect(button('jira').text()).toBe('Waiting…')
    expect(button('jira').attributes('aria-disabled')).toBe('true')
    expect(button('docs').text()).toBe('Update')

    hub.jobs = [updating({ state: 'waiting', step: null })]
    answerHub()
    asked.give(accepted())
    await settle()
    expect(button('jira').text()).toBe('Waiting…')
    await change(false, { jobs: [updating({ step: 'downloading' })] })
    expect(button('jira').text()).toBe('Downloading…')
    await change(false, { jobs: [updating()] })
    expect(button('jira').text()).toBe('Updating…')
    expect(row('jira').get('[data-test=plugin-remove]').text()).toBe('Remove')
    expect(row('jira').get('[data-test=plugin-remove]').attributes('aria-disabled')).toBe('true')
    for (const one of switchesIn('jira')) expect(one.attributes('disabled')).toBeDefined()
    // The store has it, and the agents do not yet.
    const plugins = [installed('jira', { agents: states('on', 'off') }), behind('docs')]
    await change(true, { plugins })
    expect(button('jira').text()).toBe('Updating…')
    await inside('jira', 'plugin-update')
    expect(sent(UPDATE)).toHaveLength(1)
    expect(document.activeElement).toBe(button('jira').element)

    await change(true, { jobs: [] })
    expect(button('jira').exists()).toBe(false)
    expect(document.activeElement).toBe(row('jira').element)
    expect(rowNames()).toEqual(['jira', 'docs'])
    expect(has('plugin-failure')).toBe(false)
  })

  describe('an update that fails', () => {
    it.each([
      [
        'IN_USE',
        'Some of its files are in use. End the conversations that use it, then try again.',
      ],
      ['DOWNLOAD_FAILED', `${texts.pluginDownloadFailed('this computer')}fatal: no`],
      ['TIMED_OUT', 'It took longer than 5 minutes. Try again.'],
      ['INTERNAL', "Couldn't update it: fatal: no"],
    ])('says why, and tries again: %s', async (code, why) => {
      const { state, step, error, id } = failed(code, 'fatal: no', { step: null })
      await openPlugins({
        plugins: [behind('jira')],
        jobs: [updating({ id, state, step, error })],
      })
      expect(failureIn('jira')).toBe(`${why}Try again`)
      answer(UPDATE, accepted('J2'))
      hub.jobs = [updating({ id: 'J2' })]
      answerHub()
      await inside('jira', 'plugin-try-again')
      expect(changes().map((c) => `${c.method} ${c.path}`)).toEqual([UPDATE])
      expect(has('plugin-failure')).toBe(false)
      expect(button('jira').text()).toBe('Updating…')
    })

    it('leaves it to the row when the newer one cannot be installed', async () => {
      await openPlugins({ plugins: [behind('jira')], jobs: [updating()] })
      await change(true, {
        plugins: [behind('jira', { update: update({ blocked: 'settings' }) })],
        jobs: [failed('CANT_INSTALL', 'core', { kind: 'update', plugin: 'jira', marketplace: 'M1' })],
      })
      expect(has('plugin-failure')).toBe(false)
      expect(inRow('jira', 'plugin-newer')).toEqual([
        "A newer version can't be installed: it needs settings.",
      ])
    })

    it('does not turn on what is off, nor try again what is updated', async () => {
      const failures = [{ agent: 'A1', message: 'locked' }]
      await openPlugins({
        plugins: [installed('jira', { update: null, agents: [{ id: 'A1', state: 'off' }] })],
        jobs: [
          failed('AGENTS_FAILED', '', { kind: 'update', plugin: 'jira', marketplace: 'M1', failures }),
        ],
      })
      expect(failureIn('jira')).toBe("Couldn't change agent-A1: locked")
      expect(has('plugin-try-again')).toBe(false)
    })

    it('reads the list again when there is no update', async () => {
      await openPlugins({ plugins: [behind('jira')] })
      answer(UPDATE, error(409, 'NO_UPDATE', 'core'))
      hub.plugins = [installed('jira', { update: null })]
      answerHub()
      calls.length = 0
      await inside('jira', 'plugin-update')
      expect(sent('GET /api/plugins')).toHaveLength(1)
      expect(button('jira').exists()).toBe(false)
      expect(has('plugin-failure')).toBe(false)
    })

    it('says why it was refused', async () => {
      await openPlugins({ plugins: [behind('jira'), behind('docs')] })
      answer(UPDATE, error(500, 'INTERNAL', 'the core said'))
      await inside('jira', 'plugin-update')
      expect(failureIn('jira')).toBe("Couldn't update it: the core saidTry again")
      expect(button('jira').text()).toBe('Update')
      answer(UPDATE, 'pending')
      row('jira').get<HTMLElement>('[data-test=plugin-try-again]').element.focus()
      await inside('jira', 'plugin-try-again')
      expect(sent(UPDATE)).toHaveLength(2)
      expect(has('plugin-failure')).toBe(false)
      expect(document.activeElement).toBe(row('jira').element)
    })
  })

  describe('updates all of them', () => {
    const all = () => dialog().find<HTMLElement>('[data-test=plugin-update-all]')
    const blocked = behind('stuck', { update: update({ blocked: 'settings' }) })
    const keyOf = (name: string) => `POST /api/plugins/installed/${name}/update`

    it('only when there are several', async () => {
      await openPlugins({ plugins: [installed('jira'), blocked] })
      expect(all().exists()).toBe(false)
      await change(true, { plugins: [behind('jira'), blocked] })
      expect(all().exists()).toBe(false)
      await change(true, { plugins: [behind('jira'), behind('docs'), behind('chat'), blocked] })
      expect(all().text()).toBe('Update all (3)')
      await change(false, { jobs: [updating()] })
      expect(all().text()).toBe('Update all (2)')
    })

    it('one request at a time, whatever is searched for and becomes of the others', async () => {
      const names = ['jira', 'docs', 'chat']
      await openPlugins({ plugins: [...names.map((name) => behind(name)), blocked] })
      const answers = names.map(() => later())
      names.forEach((name, i) => answer(keyOf(name), answers[i]!.reply))
      const search = dialog().get('[data-test=plugin-search]')
      await search.setValue('jira')
      expect(rowNames()).toEqual(['jira'])
      all().element.focus()
      await all().trigger('click')
      await settle()
      const asked = () => changes().map((c) => `${c.method} ${c.path}`)
      expect(asked()).toEqual([keyOf('jira')])
      expect(all().exists()).toBe(false)
      expect(dialog().element.contains(document.activeElement)).toBe(true)

      hub.jobs = [updating({ id: 'J-jira' })]
      answerHub()
      answers[0]!.give(accepted('J-jira'))
      await settle()
      expect(asked()).toEqual([keyOf('jira'), keyOf('docs')])
      answers[1]!.give(error(500, 'INTERNAL', 'the core said'))
      await settle()
      expect(asked()).toEqual(names.map(keyOf))
      hub.jobs = [...hub.jobs, updating({ id: 'J-chat', plugin: 'chat', state: 'waiting', step: null })]
      answerHub()
      answers[2]!.give(accepted('J-chat'))
      await settle()

      await search.setValue('')
      expect(button('jira').text()).toBe('Updating…')
      expect(button('chat').text()).toBe('Waiting…')
      expect(button('docs').text()).toBe('Update')
      expect(failureIn('docs')).toBe("Couldn't update it: the core saidTry again")
      expect(failureIn('jira') + failureIn('chat')).toBe('')
      expect(asked()).toHaveLength(3)
    })
  })
})
