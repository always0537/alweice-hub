// The plugins page (PRD-63): each plugin's marketplace, and the two tabs.
import { describe, expect, it } from 'vitest'
import type { OutsidePlugin, Plugin } from '../src/plugins'
import { answer } from './harness'
import {
  accepted,
  agent,
  answerHub,
  change,
  dialog,
  goTo,
  has,
  hub,
  inRow,
  inside,
  installed,
  job,
  market,
  openPlugins,
  panelOf,
  plugin,
  row,
  type Side,
  switchesIn,
  tabOf,
  textOf,
  usePlugins,
} from './plugins-helpers'

usePlugins()

const found = (name: string, marketplace: string | null): OutsidePlugin => ({
  agent: 'A1',
  kind: 'own',
  name,
  marketplace,
  version: '1.0.0',
  enabled: true,
})
const own = (name: string, over: Partial<Plugin> = {}) =>
  plugin(name, { agents: [{ id: 'A1', state: 'outside_on' }], ...over })
/** The names in a tab, those only the agents know last. */
const namesIn = (side: Side) =>
  panelOf(side)
    .findAll('[data-test=plugin], [data-test=outside-plugin]')
    .map((one) => one.get('p').text())
const labels = () => [tabOf('installed').text(), tabOf('not-installed').text()]
const chosen = () =>
  (['installed', 'not-installed'] as const).filter(
    (side) => tabOf(side).attributes('aria-selected') === 'true',
  )
const search = (text: string) => dialog().get('[data-test=plugin-search]').setValue(text)

describe('the marketplace of a plugin', () => {
  const everything = {
    marketplaces: [market('M1'), market('M2')],
    plugins: [installed('jira'), plugin('docs', { marketplace: 'M2' })],
    outside: [found('mine', 'team-tools'), found('unsaid', null)],
  }

  it('is beside its name', async () => {
    await openPlugins(everything)
    expect(inRow('jira', 'plugin-marketplace')).toEqual(['market-M1'])
    expect(inRow('docs', 'plugin-marketplace')).toEqual(['market-M2'])
    const outside = dialog().findAll('[data-test=outside-plugin]')
    expect(outside.map((one) => one.get('[data-test=plugin-marketplace]').text())).toEqual([
      'team-tools',
      'Unknown marketplace',
    ])
    const looks = dialog().findAll('[data-test=plugin-marketplace]').map((tag) => tag.classes())
    for (const look of looks) expect(look).toEqual(looks[0])
  })

  it.each([
    ['MARKET-m2', [], ['docs']],
    ['team-tools', ['mine'], []],
    ['unknown', ['unsaid'], []],
  ])('is searched too: %s', async (text, there, offered) => {
    await openPlugins(everything)
    await search(text)
    expect([namesIn('installed'), namesIn('not-installed')]).toEqual([there, offered])
  })
})

describe('the tabs', () => {
  it('each plugin is in one of them', async () => {
    await openPlugins({
      plugins: [
        plugin('offered'),
        own('mine'),
        own('mine-stuck', { install: 'extras', extras: ['agents'] }),
        own('mine-off', { agents: [{ id: 'A1', state: 'outside_off' }] }),
        plugin('left', { agents: [{ id: 'A1', state: 'leftover' }] }),
        plugin('stuck', { install: 'settings' }),
        installed('hubs'),
      ],
      outside: [found('elsewhere', 'team-tools')],
    })
    expect(namesIn('installed')).toEqual(['hubs', 'mine', 'mine-stuck', 'mine-off', 'elsewhere'])
    expect(namesIn('not-installed')).toEqual(['offered', 'left', 'stuck'])
    expect(labels()).toEqual(['Installed (5)', 'Not installed (3)'])
  })

  it('one shows at a time, and the keyboard goes from one to the other', async () => {
    await openPlugins({ plugins: [installed('jira'), plugin('docs')] })
    expect(dialog().get('[role=tablist]').attributes('aria-label')).toBe('Plugins')
    for (const side of ['installed', 'not-installed'] as const) {
      expect(tabOf(side).attributes('aria-controls')).toBe(panelOf(side).attributes('id'))
      expect(panelOf(side).attributes('aria-labelledby')).toBe(tabOf(side).attributes('id'))
    }
    const visible = () => [panelOf('installed').isVisible(), panelOf('not-installed').isVisible()]
    expect(visible()).toEqual([true, false])
    tabOf('installed').element.focus()
    for (const [key, side] of [
      ['ArrowRight', 'not-installed'],
      ['ArrowRight', 'installed'],
      ['ArrowLeft', 'not-installed'],
      ['Home', 'installed'],
      ['End', 'not-installed'],
    ] as const) {
      await tabOf(chosen()[0]!).trigger('keydown', { key })
      expect(chosen()).toEqual([side])
      expect(document.activeElement).toBe(tabOf(side).element)
      expect(tabOf(side).attributes('tabindex')).toBe('0')
    }
    expect(visible()).toEqual([false, true])
  })

  it.each<[Side, Plugin[], OutsidePlugin[]]>([
    ['installed', [plugin('docs'), installed('jira')], []],
    ['installed', [plugin('docs'), own('jira')], []],
    ['installed', [plugin('docs')], [found('mine', null)]],
    ['not-installed', [plugin('docs')], []],
  ])('starts at %s, and stays there', async (side, plugins, outside) => {
    await openPlugins({ plugins, outside })
    expect(chosen()).toEqual([side])
    const others = side === 'installed' ? [plugin('docs')] : [installed('docs'), installed('new')]
    await change(true, { plugins: others, outside: [] })
    expect(chosen()).toEqual([side])
  })

  it('a plugin stays in its place when it is installed', async () => {
    await openPlugins({ plugins: [plugin('jira'), plugin('docs')] })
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
    expect(labels()).toEqual(['Installed (1)', 'Not installed (1)'])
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

  it('a search counts in both', async () => {
    await openPlugins({ plugins: [installed('jira'), plugin('docs'), plugin('docs-too')] })
    await search('docs')
    expect(labels()).toEqual(['Installed (0)', 'Not installed (2)'])
    expect(textOf('no-plugins-match')).toBe('No plugins match "docs".')
    expect(panelOf('installed').isVisible()).toBe(true)
    await goTo('not-installed')
    expect(panelOf('not-installed').find('[data-test=no-plugins-match]').exists()).toBe(false)
    expect(namesIn('not-installed')).toEqual(['docs', 'docs-too'])
  })

  it('says when there is nothing in one', async () => {
    const said = (side: Side) =>
      panelOf(side).findAll('[data-test=no-plugins-here]').map((one) => one.text())
    await openPlugins({ plugins: [plugin('jira')] })
    expect(said('installed')).toEqual(['No plugins are installed.'])
    expect(said('not-installed')).toEqual([])
    await change(true, { plugins: [installed('jira')] })
    await goTo('installed')
    expect(said('installed')).toEqual([])
    expect(said('not-installed')).toEqual(['Every plugin is installed.'])
    // Nothing is offered.
    await change(true, { plugins: [], outside: [found('mine', null)] })
    expect(has('no-plugins-here')).toBe(false)
    await change(true, { outside: [] })
    expect(has('no-plugins-here')).toBe(false)
  })

  it('updates all of them only from the first', async () => {
    const update = { version: '2.0.0', blocked: null, extras: [], addsMcpServers: 0 }
    await openPlugins({
      agents: [agent('A1')],
      plugins: [installed('jira', { update }), installed('docs', { update }), plugin('chat')],
    })
    expect(textOf('plugin-update-all')).toBe('Update all (2)')
    await goTo('not-installed')
    expect(has('plugin-update-all')).toBe(false)
  })
})
