// Variables of Settings (PRD-68), in the whole app. How the list is read and what is sent without the
// page is in variables.test.ts; what only a real browser and core tell is in e2e/variables.spec.ts.
import { describe, expect, it } from 'vitest'
import type { DOMWrapper } from '@vue/test-utils'
import type { MachineView } from '../src/api'
import { lockNow, markUnlocked } from '../src/lock'
import { closeDialog, openSettings, ui } from '../src/ui'
import type { VariableAgent, VariableValue } from '../src/variables'
import { answer, calls, error, KINDS, lastSocket, open, state, useFakeCore, wrapper } from './harness'
import { arrive } from './prompts-helpers'
import { agentOf, fakeVariables, resync, variablesChanged } from './variables-helpers'

useFakeCore()

const ok = (body: unknown) => ({ status: 200, body })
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
  remoteVersion: '0.19.0',
  remoteApi: 1,
  features: ['files', 'plugins'],
  ...over,
})

async function hello(machines: MachineView[]) {
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map((m) => [m.id, `R-${m.id}`])) },
  })
  await arrive()
}

const AGENTS = () => [
  agentOf('A1', { name: 'work' }),
  agentOf('A2', { name: 'codex' }),
  agentOf('A3', { name: 'agy', terminal: false }),
]
const shared = (name: string, value = `${name} shared`): VariableValue => ({ name, agent: null, value })
const own = (name: string, agent: string, value = `${name} of ${agent}`): VariableValue => ({
  name,
  agent,
  value,
})
/** One shared and changed by codex, one shared by all, one codex alone has. */
const VALUES = () => [shared('TOKEN'), own('TOKEN', 'A2'), shared('URL'), own('ZONE', 'A2')]

/** Signed in with `machines`, and the page shown. */
async function start(
  agents: VariableAgent[] = AGENTS(),
  values: VariableValue[] = VALUES(),
  machines: MachineView[] = [],
) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', ok({ machines, configHosts: [] }))
  for (const { id } of machines) {
    const at = `/api/machines/${id}/api`
    answer(`GET ${at}/sessions`, ok({ sessions: [], seq: 0, run: `R-${id}` }))
    answer(`GET ${at}/quotas`, ok({ seq: 0, quotas: [] }))
    answer(`GET ${at}/agents`, ok({ agents: [] }))
    answer(`GET ${at}/agent-kinds`, ok(KINDS))
    answer(`GET ${at}/agents/scan`, ok({ clis: [], candidates: [] }))
  }
  const core = fakeVariables(agents, values)
  await open('/')
  await hello(machines)
  await show()
  return core
}
async function show() {
  openSettings('variables')
  await arrive()
}

type Place = Pick<DOMWrapper<Element>, 'find' | 'findAll' | 'text'>
const page = () => wrapper.get('[data-test=variable-manager]')
const byTest = (test: string, place: Place = wrapper) => place.find(`[data-test=${test}]`)
const has = (test: string, place: Place = wrapper) => byTest(test, place).exists()
const textsOf = (test: string, place: Place = wrapper) =>
  place.findAll(`[data-test=${test}]`).map((el) => el.text())
const row = (name: string) =>
  wrapper.findAll('[data-test=variable]').find((el) => el.attributes('aria-label') === name)!
const agentRow = (name: string, agent: string) =>
  row(name)
    .findAll('[data-test=variable-agent]')
    .find((el) => el.attributes('aria-label') === agent)!
/** The buttons of a variable, but its name's and its agents'; or those of an agent. */
const buttonsOf = (place: Place) => {
  const agents = place.find('[data-test=variable-agents]')
  return place
    .findAll('button:not([data-test=variable-name])')
    .filter((el) => !agents.exists() || !agents.element.contains(el.element))
    .map((el) => el.text())
}
const labelled = (label: string) =>
  wrapper.findAll('button').find((el) => el.attributes('aria-label') === label)
async function press(label: string) {
  const button = labelled(label)
  if (!button) throw new Error(`no button "${label}"`)
  ;(button.element as HTMLElement).focus()
  await button.trigger('click')
  await arrive()
}
async function expand(name: string) {
  await byTest('variable-name', row(name)).trigger('click')
  await arrive()
}
const values = () => textsOf('variable-value')

describe('the page', () => {
  it('has a heading, what it is about, and a machine once there are more (V10)', async () => {
    await start()
    expect(byTest('settings-heading').text()).toBe('Variables')
    expect(page().text()).toContain(
      'Agents use the shared value, unless you give one its own. New and resumed conversations use what you change here; one that is already open may not.',
    )
    expect(has('variables-machine')).toBe(false)
  })

  it('of another machine starts anew (V10)', async () => {
    await start(AGENTS(), VALUES(), [machine('a')])
    fakeVariables([agentOf('B1', { name: 'there' })], [shared('TOKEN', 'x')], 'a')
    expect(has('variables-machine')).toBe(true)
    await expand('TOKEN')
    await press('Show TOKEN')
    ui.machine = 'a'
    await arrive()
    expect(textsOf('variable-name')).toEqual(['TOKEN'])
    expect([has('variable-agents'), has('variable-value')]).toEqual([false, false])
    await expand('TOKEN')
    expect(textsOf('variable-agent-name')).toEqual(['there'])
  })

  it('of a machine that is offline says why, and asks nothing (V11)', async () => {
    await start([], [], [machine('a', { state: 'offline', reason: 'unreachable' })])
    ui.machine = 'a'
    await arrive()
    expect(byTest('variables-notice').text()).toBe('box-a is offline. Reconnect it in Machines.')
    expect(has('variable-manager')).toBe(false)
    expect(calls.filter(({ path }) => path === '/api/machines/a/api/variables')).toEqual([])
  })

  it('says when there are none, and when they cannot be read (V11)', async () => {
    const core = await start([], [])
    expect(byTest('no-variables').text()).toBe('No variables yet.')
    closeDialog()
    await arrive()
    core.fail('list', error(500, 'INTERNAL', 'The disk is gone.'))
    await show()
    expect(byTest('variables-error').text()).toBe("Couldn't read the variables: The disk is gone.")
    expect(has('no-variables')).toBe(false)
    core.fail('list', null)
    expect(byTest('variables-retry').text()).toBe('Try again')
    await byTest('variables-retry').trigger('click')
    await arrive()
    expect(has('no-variables')).toBe(true)
  })

  it('says which agents have them only in the Hub, and which could not be changed (V12)', async () => {
    await start([
      agentOf('A1', { name: 'work', error: 'settings.json is locked' }),
      agentOf('A2', { name: 'codex', error: 'not TOML' }),
      agentOf('A3', { name: 'agy', terminal: false }),
    ])
    expect(textsOf('variables-only-in-hub')).toEqual([
      'agy gets these only in conversations opened from the Hub, not in a terminal.',
    ])
    expect(textsOf('variables-agent-error')).toEqual([
      "Couldn't update work: settings.json is locked",
      "Couldn't update codex: not TOML",
    ])
  })

  it('says neither when there is nothing to say (V12)', async () => {
    await start([agentOf('A1')])
    expect([has('variables-only-in-hub'), has('variables-agent-error')]).toEqual([false, false])
  })
})

describe('the list', () => {
  it('has a line for each variable (V11)', async () => {
    await start()
    const lines = ['TOKEN', 'URL', 'ZONE'].map((name) => [
      textsOf('variable-shared', row(name)),
      textsOf('variable-owners', row(name)),
      buttonsOf(row(name)),
    ])
    expect(lines).toEqual([
      [['Shared ••••••'], ['Own: codex'], ['Show']],
      [['Shared ••••••'], [], ['Show']],
      [['No shared value'], ['Own: codex'], []],
    ])
  })

  it('opens to what each agent has (V13)', async () => {
    await start()
    const name = byTest('variable-name', row('TOKEN'))
    expect(name.attributes('aria-expanded')).toBe('false')
    await expand('TOKEN')
    await expand('ZONE')
    expect(name.attributes('aria-expanded')).toBe('true')
    const agents = (variable: string) =>
      ['work', 'codex', 'agy'].map((agent) => {
        const line = agentRow(variable, agent)
        return [byTest('variable-agent-has', line).text(), buttonsOf(line)]
      })
    expect(agents('TOKEN')).toEqual([
      ['Shared', []],
      ['Own ••••••', ['Show']],
      ['Shared', []],
    ])
    expect(agents('ZONE')).toEqual([
      ['Not set', []],
      ['Own ••••••', ['Show']],
      ['Not set', []],
    ])
    await expand('TOKEN')
    expect(has('variable-agents', row('TOKEN'))).toBe(false)
  })

  it('without agents still lists them (V11)', async () => {
    await start([], [shared('TOKEN')])
    await expand('TOKEN')
    expect(textsOf('variable-name')).toEqual(['TOKEN'])
    expect(has('variable-agent')).toBe(false)
  })
})

describe('Show', () => {
  it('is the only thing that asks for a value (V14)', async () => {
    const core = await start()
    await expand('TOKEN')
    expect(core.sent('value')).toEqual([])
    for (const { value } of VALUES()) expect(document.body.innerHTML).not.toContain(value)
  })

  it('shows one value at a time, as it is, and hides it again (V15)', async () => {
    const core = await start(AGENTS(), [shared('TOKEN', ' a\n  b '), own('TOKEN', 'A2')])
    await expand('TOKEN')
    await press('Show TOKEN')
    expect(byTest('variable-value').element.textContent).toBe(' a\n  b ')
    expect(byTest('variable-shared').text()).toBe('Shared')
    await press('Show TOKEN for codex')
    expect(values()).toEqual(['TOKEN of A2'])
    expect(labelled('Show TOKEN')!.text()).toBe('Show')
    expect(labelled('Hide TOKEN for codex')!.text()).toBe('Hide')
    await press('Hide TOKEN for codex')
    expect(values()).toEqual([])
    expect(core.sent('value')).toEqual([
      { name: 'TOKEN', agent: null },
      { name: 'TOKEN', agent: 'A2' },
    ])
  })

  it.each([
    ['the variables changed', () => variablesChanged()],
    ['events were missed', () => resync()],
  ])('hides it once %s (V15)', async (_, happen) => {
    await start()
    await press('Show TOKEN')
    expect(values()).toEqual(['TOKEN shared'])
    happen()
    await arrive()
    expect(values()).toEqual([])
  })

  it('says why it could not, and asks again (V15)', async () => {
    const core = await start()
    core.fail('value', error(500, 'INTERNAL', 'No.'))
    await press('Show TOKEN')
    expect(byTest('variable-not-shown').text()).toBe("Couldn't show it: No.")
    core.fail('value', null)
    await press('Show TOKEN')
    expect([has('variable-not-shown'), values()]).toEqual([false, ['TOKEN shared']])
  })

  it.each<[string, () => Promise<void>, string[]]>([
    ['another one', () => press('Show URL'), ['URL shared']],
    ['the variables changed', async () => variablesChanged(), []],
    ['another part', () => leaveAndReturn(), []],
    ['a lock', () => lockAndUnlock(), []],
  ])('drops an answer that comes after %s (V16)', async (_, happen, expected) => {
    const core = await start()
    const go = core.hold('value')
    await press('Show TOKEN')
    await happen()
    go()
    await arrive()
    expect(values()).toEqual(expected)
    expect(document.body.innerHTML).not.toContain('TOKEN shared')
  })

  it.each<[string, () => Promise<void>]>([
    ['another part', () => leaveAndReturn()],
    ['a lock', () => lockAndUnlock()],
    [
      'Settings closed',
      async () => {
        closeDialog()
        await arrive()
        expect(document.body.innerHTML).not.toContain('TOKEN shared')
        await show()
      },
    ],
  ])('keeps nothing across %s (V16)', async (_, happen) => {
    await start()
    await press('Show TOKEN')
    expect(values()).toEqual(['TOKEN shared'])
    await happen()
    expect(textsOf('variable-name')).toEqual(['TOKEN', 'URL', 'ZONE'])
    expect(document.body.innerHTML).not.toContain('TOKEN shared')
  })
})

async function leaveAndReturn() {
  for (const section of ['agents', 'variables']) {
    await wrapper.get(`[data-test=settings-nav-${section}]`).trigger('click')
    await arrive()
  }
}
async function lockAndUnlock() {
  lockNow()
  await arrive()
  expect(has('variable-manager')).toBe(false)
  expect(document.body.innerHTML).not.toContain('TOKEN shared')
  markUnlocked()
  await arrive()
  await hello([])
}
