// The plugins dialog (PRD-55): looking for newer plugins, updating them, and agents that are behind.
import { describe, expect, it } from 'vitest'
import type { MachineView } from '../src/api'
import type { AgentPlugin, Installable, Plugin, PluginJob, PluginUpdate } from '../src/plugins'
import { texts } from '../src/texts'
import { answer, calls, error, later, openSection, settle } from './harness'
import {
  accepted,
  agentsIn,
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
  isOff,
  job,
  listed,
  machine,
  market,
  marketRow,
  noteOf,
  notesOf,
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
  switchOf,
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
    await openSection('plugins')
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
    for (const one of switchesIn('jira')) expect(isOff(one)).toBe(true)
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

    it('but for those that are being changed', async () => {
      const removing = { kind: 'remove', plugin: 'jira', marketplace: 'M1' } as const
      const names = ['jira', 'docs', 'chat', 'maps']
      const jobs = [
        job({ ...removing, step: 'removing' }),
        job({ id: 'J2', kind: 'move', plugin: 'docs', marketplace: 'M1', state: 'waiting' }),
        // The core does these one after the other.
        job({ id: 'J3', kind: 'turn_on', plugin: 'chat', marketplace: 'M1', agent: 'A1' }),
        job({ id: 'J4', kind: 'settle', plugin: 'maps', marketplace: 'M1', agent: 'A1' }),
      ]
      await openPlugins({ plugins: names.map((name) => behind(name)), jobs })
      expect(all().text()).toBe('Update all (2)')
      await change(true, {
        jobs: [failed('AGENTS_FAILED', 'core', removing), ...jobs.slice(1)],
      })
      expect(all().text()).toBe('Update all (3)')
      await change(false, { jobs })
      expect(all().text()).toBe('Update all (2)')
      for (const name of names) answer(keyOf(name), 'pending')
      answer(keyOf('chat'), error(500, 'INTERNAL', 'the core said'))
      await all().trigger('click')
      await settle()
      expect(changes().map((c) => `${c.method} ${c.path}`)).toEqual([keyOf('chat'), keyOf('maps')])
      expect(row('jira').get('[data-test=plugin-remove]').text()).toBe('Removing…')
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

const settleKey = (id: string) => `POST /api/plugins/installed/jira/agents/${id}/settle`
const settling = (over: Partial<PluginJob> = {}) =>
  job({ kind: 'settle', plugin: 'jira', marketplace: 'M1', agent: 'A1', step: 'updating', ...over })
/** `jira` installed, with what is `left` to be done in A1. */
const leaving = (left: Partial<AgentPlugin>, version = '1.13.0') =>
  installed('jira', {
    version,
    agents: [
      { id: 'A1', state: 'on', ...left },
      { id: 'A2', state: 'on', old: null, pending: null },
    ],
  })
const inAgent = (id: string, test: string) =>
  notesOf('jira', id)
    .filter((note) => note.attributes('data-test') === test)
    .map((note) => note.text())
const again = (id: string) => noteOf('jira', id, 'plugin-settle')
/** By its agent, as every line under the switches is. */
const ofA1 = (...lines: string[]) => lines.map((line) => `agent-A1: ${line}`)

describe('an agent that is behind', () => {
  it.each<[string, Partial<AgentPlugin>, string[], string[]]>([
    ['an older version', { old: { version: '1.12.1' } }, ['Still on 1.12.1'], []],
    ['nobody knows which', { old: { version: null } }, ['Still has the earlier content'], []],
    [
      'and why',
      { old: { version: '1.12.1' }, pending: { ownLeft: false, error: '<b>locked</b>' } },
      ['Still on 1.12.1'],
      ['<b>locked</b>'],
    ],
    [
      'and no reason',
      { old: { version: '1.12.1' }, pending: { ownLeft: false, error: null } },
      ['Still on 1.12.1'],
      [],
    ],
    [
      "the user's own copy",
      { pending: { ownLeft: true, error: 'locked' } },
      ['Your own copy is still installed.'],
      ['locked'],
    ],
    [
      "the user's own copy, and an older version",
      { old: { version: '1.12.1' }, pending: { ownLeft: true, error: null } },
      ['Your own copy is still installed.', 'Still on 1.12.1'],
      [],
    ],
    [
      'it cannot use the plugin',
      { state: 'cant_use', old: { version: '1.12.1' } },
      ['Still on 1.12.1'],
      [],
    ],
  ])('says so: %s', async (_, left, said, why) => {
    await openPlugins({ agents: two, plugins: [leaving(left)] })
    expect(inAgent('A1', 'plugin-left')).toEqual(ofA1(...said))
    expect(inAgent('A1', 'plugin-left-why')).toEqual(ofA1(...why))
    expect(again('A1').text()).toBe('Try again')
    expect(again('A1').attributes('aria-disabled')).toBeUndefined()
    expect(notesOf('jira', 'A2')).toHaveLength(0)
  })

  it('has one Try again when switching it failed too', async () => {
    const turnOff = { kind: 'turn_off', plugin: 'jira', marketplace: 'M1', agent: 'A1' } as const
    const jobs = [
      failed('AGENTS_FAILED', '', { ...turnOff, failures: [{ agent: 'A1', message: 'locked' }] }),
    ]
    const buttons = () => row('jira').findAll('[data-test=plugin-agent-notes][data-id=A1] button')
    await openPlugins({
      agents: two,
      plugins: [leaving({ pending: { ownLeft: false, error: 'locked' } })],
      jobs,
    })
    expect(buttons().map((b) => b.attributes('data-test'))).toEqual(['plugin-settle'])
    expect(row('jira').text().split('locked')).toHaveLength(2)
    await change(true, { plugins: [leaving({ old: { version: '1.12.1' } })] })
    expect(buttons().map((b) => b.attributes('data-test'))).toEqual(['plugin-try-again'])
    expect(inAgent('A1', 'plugin-left')).toEqual(ofA1('Still on 1.12.1'))
  })
})

describe('tries an agent again', () => {
  const old = { old: { version: '1.12.1' } }

  it('settles it', async () => {
    await openPlugins({ agents: two, plugins: [leaving(old)] })
    const asked = later()
    answer(settleKey('A1'), asked.reply)
    again('A1').element.focus()
    await again('A1').trigger('click')
    await again('A1').trigger('click')
    await settle()
    expect(changes().map((c) => [`${c.method} ${c.path}`, c.body])).toEqual([
      [settleKey('A1'), '{}'],
    ])
    expect(again('A1').text()).toBe('Waiting…')
    hub.jobs = [settling()]
    answerHub()
    asked.give(accepted())
    await settle()
    expect(again('A1').text()).toBe('Updating…')
    for (const id of ['A1', 'A2']) expect(isOff(switchOf('jira', id))).toBe(true)

    await change(true, { jobs: [], plugins: [leaving({ old: null, pending: null })] })
    expect(again('A1').exists()).toBe(false)
    expect(document.activeElement).toBe(agentsIn('jira'))
    for (const id of ['A1', 'A2']) expect(isOff(switchOf('jira', id))).toBe(false)
  })

  it('says why that failed', async () => {
    const failures = [{ agent: 'A1', message: 'locked' }]
    await openPlugins({
      agents: two,
      plugins: [leaving({ ...old, pending: { ownLeft: false, error: null } })],
      jobs: [settling()],
    })
    await change(true, {
      jobs: [
        settling({
          state: 'failed',
          step: null,
          error: { code: 'AGENTS_FAILED', message: '' },
          failures,
        }),
      ],
    })
    expect(inAgent('A1', 'plugin-left-why')).toEqual(ofA1('locked'))
    expect(again('A1').text()).toBe('Try again')
    expect(has('plugin-failure')).toBe(false)
  })

  it('says why it was refused', async () => {
    await openPlugins({ agents: two, plugins: [leaving(old)] })
    answer(settleKey('A1'), error(409, 'UNAVAILABLE', 'CLI not found.'))
    calls.length = 0
    await again('A1').trigger('click')
    await settle()
    expect(sent('GET /api/plugins')).toHaveLength(1)
    expect(inAgent('A1', 'plugin-left-why')).toEqual(ofA1('CLI not found.'))
    expect(again('A1').text()).toBe('Try again')
  })
})

describe('says why once', () => {
  const failures = [
    { agent: 'A1', message: 'first' },
    { agent: 'A2', message: 'second' },
  ]
  const jobs = [
    failed('AGENTS_FAILED', '', { kind: 'update', plugin: 'jira', marketplace: 'M1', failures }),
  ]

  it.each<[string, Partial<AgentPlugin>, string]>([
    ['as the list says', { pending: { ownLeft: false, error: 'the list said' } }, 'the list said'],
    ['as the job says', { pending: { ownLeft: false, error: null } }, 'first'],
    ['of an older one', { old: { version: '1.12.1' } }, 'first'],
  ])('beside the switch of an agent that is behind: %s', async (_, left, why) => {
    await openPlugins({ agents: two, plugins: [leaving(left)], jobs })
    expect(inAgent('A1', 'plugin-left-why')).toEqual(ofA1(why))
    expect(inAgent('A2', 'plugin-left-why')).toEqual([])
    expect(inRow('jira', 'plugin-failure')).toEqual(["Couldn't change agent-A2: second"])
  })

  it('and nothing below when every agent says it', async () => {
    await openPlugins({
      agents: two,
      plugins: [leaving({ old: { version: '1.12.1' } })],
      jobs: jobs.map((job) => ({ ...job, failures: failures.slice(0, 1) })),
    })
    expect(inAgent('A1', 'plugin-left-why')).toEqual(ofA1('first'))
    expect(has('plugin-failure')).toBe(false)
  })
})

describe('says what failed last, not what was refused before', () => {
  const REMOVE = 'DELETE /api/plugins/installed/jira'

  it('when all are updated after removing one was refused', async () => {
    await openPlugins({ plugins: [behind('jira'), behind('docs')] })
    answer(REMOVE, error(500, 'INTERNAL', 'the core said'))
    await inside('jira', 'plugin-remove')
    await inside('jira', 'plugin-confirm-remove')
    expect(failureIn('jira')).toBe('the core saidTry again')
    answer(UPDATE, accepted())
    answer('POST /api/plugins/installed/docs/update', 'pending')
    hub.jobs = [updating()]
    answerHub()
    await dialog().get('[data-test=plugin-update-all]').trigger('click')
    await settle()
    expect(has('plugin-failure')).toBe(false)
    await change(true, {
      jobs: [updating({ state: 'failed', step: null, error: { code: 'IN_USE', message: '' } })],
    })
    expect(failureIn('jira')).toBe(`${texts.pluginInUse}Try again`)
    await inside('jira', 'plugin-try-again')
    expect([sent(REMOVE).length, sent(UPDATE).length]).toEqual([1, 2])
  })

  it('when another page updates it after that was refused', async () => {
    await openPlugins({ plugins: [behind('jira')] })
    answer(UPDATE, error(500, 'INTERNAL', 'the core said'))
    await inside('jira', 'plugin-update')
    await change(false, { jobs: [updating()] })
    expect(has('plugin-failure')).toBe(false)
  })

  it('when an agent is switched after settling it was refused', async () => {
    const jobs = [
      failed('AGENTS_FAILED', '', {
        kind: 'turn_off',
        plugin: 'jira',
        marketplace: 'M1',
        agent: 'A1',
        failures: [{ agent: 'A1', message: 'locked' }],
      }),
    ]
    await openPlugins({
      agents: two,
      plugins: [leaving({ pending: { ownLeft: false, error: null } })],
    })
    answer(settleKey('A1'), error(500, 'INTERNAL', 'the core said'))
    await again('A1').trigger('click')
    await settle()
    expect(inAgent('A1', 'plugin-left-why')).toEqual(ofA1('the core said'))
    const asked = later()
    answer('PUT /api/plugins/installed/jira/agents/A1', asked.reply)
    await switchOf('jira', 'A1').trigger('click')
    await settle()
    expect(inAgent('A1', 'plugin-left-why')).toEqual([])
    hub.jobs = jobs
    answerHub()
    asked.give(accepted())
    await settle()
    expect(inAgent('A1', 'plugin-left-why')).toEqual(ofA1('locked'))
  })
})
