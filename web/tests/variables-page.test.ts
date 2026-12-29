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
      [['Shared ••••••'], ['Own: codex'], ['Show', 'Edit', 'Delete']],
      [['Shared ••••••'], [], ['Show', 'Edit', 'Delete']],
      [['No shared value'], ['Own: codex'], ['Edit', 'Delete']],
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
      ['Shared', ['Set own value']],
      ['Own ••••••', ['Show', 'Edit', 'Use shared']],
      ['Shared', ['Set own value']],
    ])
    expect(agents('ZONE')).toEqual([
      ['Not set', ['Set own value']],
      ['Own ••••••', ['Show', 'Edit', 'Delete']],
      ['Not set', ['Set own value']],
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

const field = (test: string) => wrapper.get<HTMLInputElement>(`[data-test=variable-form-${test}]`)
const type = (test: string, text: string) => field(test).setValue(text)
const isOff = (test: string) => field(test).attributes('disabled') !== undefined
const focused = () => document.activeElement as HTMLElement
async function add() {
  const button = byTest('variable-add')
  ;(button.element as HTMLElement).focus()
  await button.trigger('click')
  await arrive()
}
async function pick(agent: string) {
  await wrapper.get('[data-test=variable-form] [aria-haspopup=listbox]').trigger('click')
  await arrive()
  const option = wrapper
    .findAll('[data-test=variable-form] [role=option]')
    .find((el) => el.text() === agent)!
  await option.trigger('mousedown')
  await arrive()
}
async function submit() {
  await byTest('variable-form').trigger('submit')
  await arrive()
}

describe('Add variable', () => {
  it('saves a shared value, or one of an agent (V17)', async () => {
    const core = await start()
    await add()
    expect(textsOf('variable-form').join()).toMatch(/Name.*Value.*For.*All agents/s)
    await type('name', ' NEW ')
    await type('value', ' x ')
    await submit()
    expect(textsOf('variable-name')).toEqual(['NEW', 'TOKEN', 'URL', 'ZONE'])
    await add()
    expect([field('name').element.value, field('value').element.value]).toEqual(['', ''])
    await type('name', 'NEW')
    await pick('codex')
    await submit()
    expect(core.sent('set')).toEqual([
      { set: [{ name: 'NEW', agent: null, value: ' x ' }] },
      { set: [{ name: 'NEW', agent: 'A2', value: '' }] },
    ])
    expect(textsOf('variable-owners', row('NEW'))).toEqual(['Own: codex'])
  })

  it.each<[string, string, string]>([
    ['keeps the lines of a value', '-----BEGIN KEY-----\r\nab\n\ncd\n', '-----BEGIN KEY-----\nab\n\ncd\n'],
    ['drops the line break after a value of one line', 'token \r\n', 'token '],
  ])('%s', async (_, typed, saved) => {
    const core = await start()
    await add()
    await type('name', 'KEY')
    await type('value', typed)
    await submit()
    expect(core.sent('set')).toEqual([{ set: [{ name: 'KEY', agent: null, value: saved }] }])
    expect(has('variable-form')).toBe(false)
  })

  it('says what it replaces, and needs a name (V17)', async () => {
    await start()
    await add()
    expect(isOff('save')).toBe(true)
    await type('name', '  ')
    expect(isOff('save')).toBe(true)
    await type('name', ' TOKEN')
    expect(isOff('save')).toBe(false)
    expect(textsOf('variable-form-replaces')).toEqual(['Replaces the shared value of TOKEN.'])
    await pick('codex')
    expect(textsOf('variable-form-replaces')).toEqual(['Replaces the value of TOKEN for codex.'])
    await pick('work')
    expect(has('variable-form-replaces')).toBe(false)
    await pick('All agents')
    await type('name', 'ZONE')
    expect(has('variable-form-replaces')).toBe(false)
  })

  it('that is refused says why and keeps what was typed (V17)', async () => {
    const core = await start()
    core.fail('set', error(400, 'BAD_NAME', 'a name can’t have that'))
    await add()
    await type('name', 'A=B')
    await type('value', 'x')
    await submit()
    expect(textsOf('variable-form-error')).toEqual(["Couldn't save: a name can’t have that"])
    expect([field('name').element.value, field('value').element.value]).toEqual(['A=B', 'x'])
    core.fail('set', null)
    await submit()
    expect(has('variable-form')).toBe(false)
  })

  it('cannot save for an agent that is gone', async () => {
    const core = await start()
    await add()
    await type('name', 'NEW')
    await pick('codex')
    core.removeAgent('A2')
    variablesChanged()
    await arrive()
    expect(isOff('save')).toBe(true)
  })

  it('saves once, and what is typed meanwhile stays', async () => {
    const core = await start()
    await add()
    await type('name', 'NEW')
    await type('value', 'one')
    const go = core.hold('set')
    await submit()
    expect(byTest('variable-form-save').attributes('aria-disabled')).toBe('true')
    await type('value', 'two')
    await submit()
    go()
    await arrive()
    expect(core.sent('set')).toHaveLength(1)
    expect(field('value').element.value).toBe('two')
    await submit()
    expect(core.values().find(({ name }) => name === 'NEW')!.value).toBe('two')
    expect(has('variable-form')).toBe(false)
  })
})

describe('changing a value', () => {
  it.each<[string, string, string, string | null]>([
    ['Edit TOKEN', 'TOKEN', 'New shared value of TOKEN', null],
    ['Edit ZONE', 'ZONE', 'New shared value of ZONE', null],
    ['Edit TOKEN for codex', 'TOKEN', 'New value of TOKEN for codex', 'A2'],
    ['Set own value TOKEN for work', 'TOKEN', 'New value of TOKEN for work', 'A1'],
  ])('%s starts empty, says whose it is, and can save nothing (V18)', async (label, name, says, agent) => {
    const core = await start()
    await expand(name)
    await press(label)
    expect(textsOf('variable-form-label')).toEqual([says])
    expect([has('variable-form-name'), field('value').element.value]).toEqual([false, ''])
    expect(has('variable-form-replaces')).toBe(false)
    await submit()
    expect(core.sent('set')).toEqual([{ set: [{ name, agent, value: '' }] }])
    expect(core.sent('value')).toEqual([])
  })

  it('hides the value that was shown (V15)', async () => {
    await start()
    await press('Show TOKEN')
    await press('Edit URL')
    expect(values()).toEqual(['TOKEN shared'])
    await submit()
    expect(values()).toEqual([])
  })
})

describe('a form', () => {
  it('is one at a time, with the focus in its first field (V19)', async () => {
    await start()
    await expand('TOKEN')
    await add()
    expect(focused()).toBe(field('name').element)
    await press('Edit TOKEN')
    expect(wrapper.findAll('[data-test=variable-form]')).toHaveLength(1)
    expect(focused()).toBe(field('value').element)
    await press('Edit TOKEN for codex')
    expect(textsOf('variable-form-label')).toEqual(['New value of TOKEN for codex'])
    expect(focused()).toBe(field('value').element)
    await type('value', 'typed')
    await press('Edit TOKEN for codex')
    expect(focused()).toBe(field('value').element)
    expect(field('value').element.value).toBe('typed')
  })

  it.each(['Edit TOKEN', 'Set own value TOKEN for work'])(
    'gives the focus back to %s when cancelled and when saved (V19)',
    async (label) => {
      await start()
      await expand('TOKEN')
      const button = labelled(label)!.element
      await press(label)
      await byTest('variable-form-cancel').trigger('click')
      await arrive()
      expect([has('variable-form'), focused()]).toEqual([false, button])
      await press(label)
      await submit()
      expect([has('variable-form'), focused()]).toEqual([false, button])
    },
  )

  it('gives the focus back to Add variable (V19)', async () => {
    await start()
    await add()
    await type('name', 'NEW')
    await submit()
    expect(focused()).toBe(byTest('variable-add').element)
  })

  it('shows what is typed, and keeps none of it (V20)', async () => {
    await start()
    const before = { ...localStorage }
    await add()
    await type('name', 'NEW')
    await type('value', 'typed secret')
    for (const test of ['name', 'value']) {
      expect(field(test).element.type).toBe(test === 'name' ? 'text' : 'textarea')
      expect(field(test).attributes()).toMatchObject({
        autocomplete: 'off',
        autocapitalize: 'off',
        spellcheck: 'false',
      })
    }
    expect({ ...localStorage }).toEqual(before)
    await leaveAndReturn()
    await add()
    expect(field('value').element.value).toBe('')
  })

  it('is not moved by an error that comes or goes (V21)', async () => {
    const core = await start([
      agentOf('A1', { name: 'work', error: 'locked' }),
      agentOf('A2', { name: 'codex' }),
    ])
    await press('Edit TOKEN')
    await type('value', 'typed')
    core.change('A1', { error: null })
    core.change('A2', { error: 'not TOML' })
    variablesChanged()
    await arrive()
    expect(core.sent('list')).toHaveLength(2)
    expect(textsOf('variables-agent-error')).toEqual(["Couldn't update work: locked"])
    expect([focused(), field('value').element.value]).toEqual([field('value').element, 'typed'])
    await byTest('variable-form-cancel').trigger('click')
    await arrive()
    expect(textsOf('variables-agent-error')).toEqual(["Couldn't update codex: not TOML"])
  })

  it('stays when someone else deletes its variable, and adds it again', async () => {
    const core = await start()
    await expand('TOKEN')
    await press('Edit TOKEN for codex')
    await type('value', 'typed')
    core.drop('TOKEN')
    variablesChanged()
    await arrive()
    expect(textsOf('variable-name')).toEqual(['TOKEN', 'URL', 'ZONE'])
    expect([focused(), field('value').element.value]).toEqual([field('value').element, 'typed'])
    await submit()
    expect(core.values()).toContainEqual({ name: 'TOKEN', agent: 'A2', value: 'typed' })

    await press('Edit TOKEN for codex')
    core.drop('TOKEN')
    variablesChanged()
    await arrive()
    await byTest('variable-form-cancel').trigger('click')
    await arrive()
    expect(textsOf('variable-name')).toEqual(['URL', 'ZONE'])
    expect(page().element.contains(focused())).toBe(true)
  })

  it('goes with its agent, and with the row that is closed', async () => {
    const core = await start()
    await expand('TOKEN')
    await press('Edit TOKEN for codex')
    await expand('TOKEN')
    await expand('TOKEN')
    expect(has('variable-form')).toBe(false)
    await press('Edit TOKEN for codex')
    core.removeAgent('A2')
    variablesChanged()
    await arrive()
    core.change('A1', { error: 'locked' })
    variablesChanged()
    await arrive()
    expect(has('variable-form')).toBe(false)
    expect(textsOf('variables-agent-error')).toEqual(["Couldn't update work: locked"])
  })
})

const confirm = async (what: 'go' | 'cancel') => {
  const button = byTest(`variable-delete-${what}`)
  ;(button.element as HTMLElement).focus()
  await button.trigger('click')
  await arrive()
}
const question = () => textsOf('variable-delete-text')

describe('Delete', () => {
  it('asks first, and names the settings it is deleted from (V22)', async () => {
    const core = await start()
    await press('Delete TOKEN')
    expect(question()).toEqual([
      'Delete TOKEN? It is also deleted from the settings of work, codex.',
    ])
    expect(focused()).toBe(byTest('variable-delete-cancel').element)
    await confirm('cancel')
    expect(question()).toEqual([])
    expect(focused()).toBe(labelled('Delete TOKEN')!.element)
    await press('Delete ZONE')
    expect(question()).toEqual(['Delete ZONE? It is also deleted from the settings of codex.'])
    expect(core.sent('remove')).toEqual([])

    await confirm('go')
    expect(core.sent('remove')).toEqual([{ name: 'ZONE', agent: null }])
    expect(textsOf('variable-name')).toEqual(['TOKEN', 'URL'])
    expect(focused()).toBe(page().element)
  })

  it('says less when no settings have it (V22)', async () => {
    await start(AGENTS(), [own('TOKEN', 'A3')])
    await press('Delete TOKEN')
    expect(question()).toEqual(['Delete TOKEN?'])
  })

  it('that fails says where and why, and can be pressed again (V22)', async () => {
    const core = await start()
    core.failRemovals({ agent: 'A2', message: 'config.toml is locked' })
    await press('Delete TOKEN')
    await confirm('go')
    expect(textsOf('variable-delete-error', row('TOKEN'))).toEqual([
      "Couldn't delete it from codex: config.toml is locked",
    ])
    expect(question()).toEqual([])
    expect(focused()).toBe(labelled('Delete TOKEN')!.element)
    core.failRemovals()
    await press('Delete TOKEN')
    expect(has('variable-delete-error')).toBe(false)
    await confirm('go')
    expect(textsOf('variable-name')).toEqual(['URL', 'ZONE'])
  })

  it('takes the form of the variable with it (V22)', async () => {
    await start()
    await press('Edit TOKEN')
    await press('Delete TOKEN')
    await confirm('go')
    expect([has('variable-form'), textsOf('variable-name')]).toEqual([false, ['URL', 'ZONE']])
    expect(focused()).toBe(page().element)
  })

  it('and Save wait while something is saved or deleted', async () => {
    const core = await start()
    await expand('TOKEN')
    await add()
    await type('name', 'NEW')
    await press('Delete URL')
    const go = core.hold('remove')
    await confirm('go')
    for (const label of ['Delete TOKEN', 'Use shared TOKEN for codex']) {
      expect(labelled(label)!.attributes('aria-disabled')).toBe('true')
      await press(label)
    }
    await confirm('go')
    expect(byTest('variable-form-save').attributes('aria-disabled')).toBe('true')
    await submit()
    expect(core.sent('remove')).toHaveLength(1)
    expect(core.sent('set')).toEqual([])
    expect(question()).toHaveLength(1)
    go()
    await arrive()
    expect(labelled('Delete TOKEN')!.attributes('aria-disabled')).toBeUndefined()
  })
})

describe("an agent's own value", () => {
  it('goes at once when there is a shared one (V23)', async () => {
    const core = await start()
    await expand('TOKEN')
    await press('Show TOKEN for codex')
    await press('Use shared TOKEN for codex')
    expect(question()).toEqual([])
    expect(core.sent('remove')).toEqual([{ name: 'TOKEN', agent: 'A2' }])
    const line = agentRow('TOKEN', 'codex')
    expect([byTest('variable-agent-has', line).text(), values()]).toEqual(['Shared', []])
    expect(focused()).toBe(line.element)
  })

  it('that cannot go says why (V23)', async () => {
    const core = await start()
    await expand('TOKEN')
    core.fail('remove', 'network-error')
    await press('Use shared TOKEN for codex')
    expect(byTest('variable-delete-error', agentRow('TOKEN', 'codex')).text()).toMatch(
      /^Couldn't delete it: Can't reach/,
    )
    expect(focused()).toBe(labelled('Use shared TOKEN for codex')!.element)
  })

  it('is asked about when there is no other (V23)', async () => {
    const core = await start(AGENTS(), [own('ZONE', 'A2'), own('ZONE', 'A3')])
    await expand('ZONE')
    await press('Delete ZONE for agy')
    expect(question()).toEqual(['Delete ZONE for agy?'])
    await confirm('cancel')
    await press('Delete ZONE for codex')
    expect(question()).toEqual(['Delete ZONE for codex? It is also deleted from its settings.'])
    expect(focused()).toBe(byTest('variable-delete-cancel').element)
    expect(core.sent('remove')).toEqual([])
    await confirm('go')
    expect(core.sent('remove')).toEqual([{ name: 'ZONE', agent: 'A2' }])
    expect(byTest('variable-agent-has', agentRow('ZONE', 'codex')).text()).toBe('Not set')
    expect(focused()).toBe(agentRow('ZONE', 'codex').element)
  })

  it('is not asked about any more once someone else set a shared one', async () => {
    const core = await start()
    await expand('ZONE')
    await press('Delete ZONE for codex')
    core.put(shared('ZONE'))
    variablesChanged()
    await arrive()
    expect(question()).toEqual([])
    expect(page().element.contains(focused())).toBe(true)
  })
})

async function paste(text: string) {
  const button = byTest('variable-paste')
  ;(button.element as HTMLElement).focus()
  await button.trigger('click')
  await byTest('variable-paste-text').setValue(text)
  await arrive()
}
const pasted = () => wrapper.get<HTMLTextAreaElement>('[data-test=variable-paste-text]')
const canPaste = () => byTest('variable-paste-save').attributes('disabled') === undefined
async function savePasted() {
  await byTest('variable-paste-form').trigger('submit')
  await arrive()
}

describe('Paste many', () => {
  it('says what is wrong and what is replaced while typing, and saves the rest (V24)', async () => {
    const core = await start()
    await paste('')
    expect(focused()).toBe(pasted().element)
    expect(byTest('variable-paste-form').text()).toMatch(
      /^One NAME=value on each line.*They are saved as shared values\./s,
    )
    expect(canPaste()).toBe(false)
    await pasted().setValue('oops')
    expect([textsOf('variable-paste-problem'), canPaste()]).toEqual([
      ['Line 1: there is no "="'],
      false,
    ])
    await pasted().setValue('# mine\nTOKEN=1\n  oops \n\nNEW=a=b\n=x\nZONE=2\nURL=3')
    expect(textsOf('variable-paste-problem')).toEqual([
      'Line 3: there is no "="',
      'Line 6: there is no name',
    ])
    expect(textsOf('variable-paste-replaces')).toEqual([
      'Replaces the shared value of TOKEN, URL.',
    ])
    await savePasted()
    expect(core.sent('set')).toEqual([
      {
        set: [
          { name: 'TOKEN', agent: null, value: '1' },
          { name: 'NEW', agent: null, value: 'a=b' },
          { name: 'ZONE', agent: null, value: '2' },
          { name: 'URL', agent: null, value: '3' },
        ],
      },
    ])
    expect(textsOf('variable-name')).toEqual(['NEW', 'TOKEN', 'URL', 'ZONE'])
    expect(pasted().element.value).toBe('  oops \n=x')
    expect([canPaste(), focused()]).toEqual([false, pasted().element])

    await pasted().setValue('OOPS=1')
    await savePasted()
    expect(has('variable-paste-form')).toBe(false)
    expect(focused()).toBe(byTest('variable-paste').element)
  })

  it('keeps the text when it is too much, and when it fails (V25)', async () => {
    const core = await start()
    core.fail('set', { status: 413 })
    await paste('A=1\noops')
    await savePasted()
    expect(textsOf('variable-paste-error')).toEqual(['This is too much to save at once.'])
    expect(pasted().element.value).toBe('A=1\noops')
    core.fail('set', error(500, 'INTERNAL', 'the disk is full'))
    await savePasted()
    expect(textsOf('variable-paste-error')).toEqual(["Couldn't save: the disk is full"])
    expect(pasted().element.value).toBe('A=1\noops')
  })

  it('keeps what is typed while it saves', async () => {
    const core = await start()
    await paste('A=1')
    const go = core.hold('set')
    await savePasted()
    await pasted().setValue('A=1\nB=2')
    go()
    await arrive()
    expect(pasted().element.value).toBe('A=1\nB=2')
  })

  it('takes the place of another form', async () => {
    await start()
    await add()
    await paste('A=1')
    expect([has('variable-form'), has('variable-paste-form')]).toEqual([false, true])
    await byTest('variable-paste-cancel').trigger('click')
    await arrive()
    expect([has('variable-paste-form'), focused()]).toEqual([false, byTest('variable-paste').element])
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
