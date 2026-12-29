// The plugins page (PRD-67): what updates itself, and turning that on and off.
import { describe, expect, it } from 'vitest'
import { texts } from '../src/texts'
import { answer, calls, error, later, openSection, settle } from './harness'
import {
  answerHub,
  change,
  changes,
  dialog,
  found,
  goTo,
  has,
  type Hub,
  hub,
  inRow,
  inside,
  installed,
  isOff,
  LIST,
  machine,
  market,
  marketRow,
  openPlugins,
  openWith,
  outside,
  outsideKey,
  outsideRow,
  pick,
  plugin,
  press,
  remote,
  row,
  sent,
  start,
  usePlugins,
} from './plugins-helpers'

usePlugins()

/** The switches of one kind: whose, what a press asks for, and a hub that has it so. */
const KINDS = [
  {
    kind: 'plugin',
    path: '/plugins/installed/jira/auto-update',
    rowOf: () => row('jira'),
    set: (on: boolean): Partial<Hub> => ({ plugins: [installed('jira', { autoUpdate: on })] }),
  },
  {
    kind: 'marketplace',
    path: '/plugins/marketplaces/M1/auto-update',
    rowOf: () => marketRow('M1'),
    set: (on: boolean): Partial<Hub> => ({ marketplaces: [market('M1', { autoUpdate: on })] }),
  },
]
type Kind = (typeof KINDS)[number]
const [PLUGIN, MARKETPLACE] = KINDS as [Kind, Kind]

const switchOf = ({ kind, rowOf }: Kind) =>
  rowOf().get<HTMLButtonElement>(`[data-test=${kind}-auto-update] [role=switch]`)
const isOn = (one: Kind) => switchOf(one).attributes('aria-checked') === 'true'
const failureIn = ({ rowOf }: Kind) =>
  rowOf()
    .findAll('[data-test=auto-update-failure]')
    .map((failure) => failure.text())
const turn = async (one: Kind) => {
  await switchOf(one).trigger('click')
  await settle()
}
/** The page with one of each, both in sight. */
const both = async () => {
  await openPlugins({ plugins: [installed('jira')] })
  await press('marketplaces-button')
}

describe('the auto-update switches', () => {
  it('each has its switch', async () => {
    Object.assign(hub, {
      marketplaces: [market('M1'), market('M2', { autoUpdate: false })],
      plugins: [installed('jira'), installed('docs', { autoUpdate: false })],
    })
    answerHub()
    // They do not wait for the agents.
    answer(outsideKey('A1'), 'pending')
    await start()
    await openSection('plugins')
    const looks = (of: ReturnType<typeof row>, kind: string) => {
      const one = of.get(`[data-test=${kind}-auto-update]`)
      const button = one.get('[role=switch]')
      return [one.text(), button.attributes('aria-label'), button.attributes('aria-checked')]
    }
    expect(looks(row('jira'), 'plugin')).toEqual(['Auto-update', 'Auto-update', 'true'])
    expect(looks(row('docs'), 'plugin')).toEqual(['Auto-update', 'Auto-update', 'false'])
    expect(looks(marketRow('M1'), 'marketplace')).toEqual(['Auto-update', 'Auto-update', 'true'])
    expect(looks(marketRow('M2'), 'marketplace')).toEqual(['Auto-update', 'Auto-update', 'false'])
  })

  it('only what is installed, for all projects', async () => {
    hub.outside = { A1: outside(found('mine')) }
    await openPlugins({
      plugins: [installed('jira'), plugin('new'), installed('left', { removing: { error: 'no' } })],
      projects: [{ key: 'p', name: 'hub', root: '/w/hub', set: {}, problems: {} }],
    })
    const all = () => dialog().findAll('[data-test=plugin-auto-update]')
    expect(all()).toHaveLength(1)
    expect(inRow('jira', 'plugin-auto-update')).toEqual(['Auto-update'])
    await goTo('outside')
    expect(outsideRow('mine').find('[role=switch]').exists()).toBe(false)

    await dialog().get('[data-test=plugins-project] button').trigger('click')
    await settle()
    await dialog().findAll('[data-test=plugins-project] [role=option]')[1]!.trigger('mousedown')
    await settle()
    expect(dialog().findAll('[data-test=project-switches]')).toHaveLength(2)
    expect(all()).toEqual([])
  })

  it.each(KINDS)('a press shows at once: $kind', async (one) => {
    await both()
    const [saved, list] = [later(), later()]
    answer(`PUT /api${one.path}`, saved.reply)
    switchOf(one).element.focus()
    await turn(one)
    expect(isOn(one)).toBe(false)
    expect(isOff(switchOf(one))).toBe(true)
    await turn(one)
    expect(changes().map((c) => [`${c.method} ${c.path}`, c.body])).toEqual([
      [`PUT /api${one.path}`, '{"on":false}'],
    ])
    expect(document.activeElement).toBe(switchOf(one).element)

    // Saved, and what is shown is still the list from before.
    answer(LIST, list.reply)
    saved.give({ status: 204 })
    await settle()
    expect([isOn(one), isOff(switchOf(one))]).toEqual([false, true])
    const { outside: _, ...now } = { ...hub, ...one.set(false) }
    list.give({ status: 200, body: now })
    await settle()
    expect([isOn(one), isOff(switchOf(one))]).toEqual([false, false])
    expect(document.activeElement).toBe(switchOf(one).element)
    expect(failureIn(one)).toEqual([])
  })

  describe('one that is not saved goes back', () => {
    it.each(KINDS)('this computer says why: $kind', async (one) => {
      await both()
      answer(`PUT /api${one.path}`, error(500, 'INTERNAL', 'the core said'), { status: 204 })
      await turn(one)
      expect([isOn(one), isOff(switchOf(one))]).toEqual([true, false])
      expect(failureIn(one)).toEqual(['the core said'])
      expect(dialog().findAll('[data-test=auto-update-failure]')).toHaveLength(1)

      Object.assign(hub, one.set(false))
      answerHub()
      await turn(one)
      expect(isOn(one)).toBe(false)
      expect(failureIn(one)).toEqual([])
    })

    it.each(KINDS)('another machine cannot be reached: $kind', async (one) => {
      await openWith(machine('a'))
      hub.plugins = [installed('jira')]
      answerHub('a')
      await pick('box-a')
      answer(`PUT ${remote('a')}${one.path}`, 'network-error')
      await turn(one)
      expect(isOn(one)).toBe(true)
      expect(failureIn(one)).toEqual([texts.machineUnreachable])
    })

    it.each([
      { ...PLUGIN, status: 404, code: 'NOT_FOUND', over: { plugins: [plugin('jira')] } },
      {
        ...PLUGIN,
        status: 409,
        code: 'PLUGIN_REMOVING',
        over: { plugins: [installed('jira', { removing: { error: null } })] },
      },
      { ...MARKETPLACE, status: 404, code: 'NOT_FOUND', over: { marketplaces: [] } },
    ])('the list is out of date: $kind, $code', async ({ over, status, code, ...one }) => {
      await both()
      answer(`PUT /api${one.path}`, error(status, code, 'the core said'))
      Object.assign(hub, over)
      answerHub()
      calls.length = 0
      await turn(one)
      expect(sent(LIST)).toHaveLength(1)
      expect(has(`${one.kind}-auto-update`)).toBe(false)
      expect(has('auto-update-failure')).toBe(false)
      expect(dialog().text()).not.toContain('the core said')
    })
  })

  it('one does not turn the other off', async () => {
    const update = { version: '2.0.0', blocked: null, extras: [], addsMcpServers: 0 }
    await openPlugins({
      ...MARKETPLACE.set(false),
      plugins: [installed('jira'), installed('docs', { autoUpdate: false, update })],
    })
    answer(`PUT /api${PLUGIN.path}`, { status: 204 })
    Object.assign(hub, { plugins: [installed('jira', { autoUpdate: false }), hub.plugins[1]!] })
    answerHub()
    expect(isOff(switchOf(PLUGIN))).toBe(false)
    await turn(PLUGIN)
    expect(isOn(PLUGIN)).toBe(false)
    answer(`PUT /api${MARKETPLACE.path}`, { status: 204 })
    Object.assign(hub, MARKETPLACE.set(true))
    answerHub()
    expect(isOff(switchOf(MARKETPLACE))).toBe(false)
    await turn(MARKETPLACE)
    expect([isOn(PLUGIN), isOn(MARKETPLACE)]).toEqual([false, true])

    expect(inRow('docs', 'plugin-newer')).toEqual(['Update available: 1.0.0 → 2.0.0'])
    answer('POST /api/plugins/installed/docs/update', 'pending')
    await inside('docs', 'plugin-update')
    expect(sent('POST /api/plugins/installed/docs/update')).toHaveLength(1)
  })

  it.each(KINDS)('follows another page: $kind', async (one) => {
    await both()
    answer(`PUT /api${one.path}`, error(500, 'INTERNAL', 'the core said'))
    await turn(one)
    await change(true, one.set(false))
    expect(isOn(one)).toBe(false)
    // That was about turning it off.
    expect(failureIn(one)).toEqual([])
    await change(true, one.set(true))
    expect(isOn(one)).toBe(true)
  })
})
