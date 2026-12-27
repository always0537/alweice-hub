// The Project plugins dialog (PRD-54): what it shows of a conversation's project, and changing it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { resetRestarts } from '../src/restart'
import type { Blocked, ProjectPlugin, ProjectPluginList } from '../src/projectPlugins'
import { texts } from '../src/texts'
import { closeDialog, openProjectPlugins, ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'
import { changedTo, listed, machine, plugin, viewOf } from './project-plugins-helpers'

useFakeCore()

const PLUGINS = '/api/plugins/sessions/S1'
const LIST = `GET ${PLUGINS}`
const REMOTE = '/api/machines/a/api'
const REMOTE_LIST = `GET ${REMOTE}/plugins/sessions/S1`
const JIRA = `PUT ${PLUGINS}/jira`

const S1 = sessionOf('S1', { state: 'running', lastSentAt: 1 })

let seq = 0
beforeEach(() => {
  seq = 0
})
afterEach(() => {
  resetRestarts()
  closeDialog()
})

function event(type: string, data: unknown, over: Record<string, unknown> = {}) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data, ...over })
}

/** Signed in on S1, the events connected. */
async function start(...machines: MachineView[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions: [S1], seq: 0, run: 'R' } })
  answer('GET /api/sessions/S1/items', viewOf(S1))
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const { id } of machines) {
    const sessions = { sessions: [S1], seq: 0, run: `R-${id}` }
    answer(`GET /api/machines/${id}/api/sessions`, { status: 200, body: sessions })
    answer(`GET /api/machines/${id}/api/agents`, { status: 200, body: { agents: [] } })
    answer(`GET /api/machines/${id}/api/quotas`, { status: 200, body: { seq: 0, quotas: [] } })
    answer(`GET /api/machines/${id}/api/sessions/S1/items`, viewOf(S1))
  }
  await open('/sessions/S1')
  lastSocket().serverOpen()
  lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

/** The dialog open on this computer's S1, whose project has `over`. */
async function openWith(over: Partial<ProjectPluginList> = {}) {
  answer(LIST, listed(over))
  await start()
  openProjectPlugins('local', 'S1')
  await settle()
}

/** The project has `over` now, and the core says so. */
async function change(over: Partial<ProjectPluginList>) {
  answer(LIST, listed(over))
  event('plugins.changed', { done: true })
  await settle()
}

const dialog = () => wrapper.get('dialog')
const has = (test: string) => dialog().find(`[data-test=${test}]`).exists()
const textOf = (test: string) => dialog().get(`[data-test=${test}]`).text()
const press = async (test: string) => {
  await dialog().get(`[data-test=${test}]`).trigger('click')
  await settle()
}
const row = (name: string) => dialog().get(`[data-test=project-plugin][data-name="${name}"]`)
const names = () => dialog().findAll('[data-test=project-plugin]').map((r) => r.attributes('data-name'))
const switchOf = (name: string) => row(name).get<HTMLButtonElement>('[role=switch]')
const isOn = (name: string) => switchOf(name).attributes('aria-checked') === 'true'
const useDefault = (name: string) => row(name).find<HTMLButtonElement>('[data-test=plugin-use-default]')
const inRow = (name: string, test: string) =>
  row(name)
    .findAll(`[data-test=${test}]`)
    .map((n) => n.text())
const asked = (part: string) =>
  calls.filter((c) => c.path.includes(part)).map((c) => `${c.method} ${c.path}`)
const bodies = () => calls.filter((c) => c.method === 'PUT').map((c) => JSON.parse(c.body!))

describe('what it says on top', () => {
  it('on this computer', async () => {
    const first = later()
    answer(LIST, first.reply)
    await start()
    openProjectPlugins('local', 'S1')
    await settle()
    expect(dialog().get('h2').text()).toBe('Project plugins')
    expect(textOf('plugins-loading')).toBe('Loading plugins…')
    expect(textOf('project-place')).toBe('work')
    first.give(listed())
    await settle()
    expect(has('plugins-loading')).toBe(false)
    expect(textOf('project-place')).toBe('hub · work')
    expect(dialog().get('[data-test=project-about]').findAll('p').map((p) => p.text())).toEqual([
      'For this project only, in conversations from the Hub and in the terminal.',
      "Plugins installed outside the Hub aren't shown here.",
    ])
  })

  it.each([
    [
      'an older one',
      ['plugins', 'project-plugins'],
      'Only for conversations in Alweice Hub. Nothing is written to the project.',
    ],
    [
      'one that writes to the project',
      ['plugins', 'project-plugins', 'plugin-settings'],
      'For this project only, in conversations from the Hub and in the terminal.',
    ],
  ])('says where it counts on another machine: %s', async (_, features, scope) => {
    answer(REMOTE_LIST, listed())
    await start(machine('a', { features }))
    openProjectPlugins('a', 'S1')
    await settle()
    expect(dialog().get('[data-test=project-about] p').text()).toBe(scope)
  })

  it('on another machine', async () => {
    answer(REMOTE_LIST, listed())
    await start(machine('a'))
    openProjectPlugins('a', 'S1')
    await settle()
    expect(textOf('project-place')).toBe('hub · work · box-a')
    expect(names()).toEqual(['jira'])
    expect(asked('/plugins')).toEqual([REMOTE_LIST])
  })
})

describe('without a list', () => {
  it('that cannot be read: why, and another try', async () => {
    answer(LIST, error(500, 'INTERNAL', 'Something went wrong; see logs/core.log.'), listed())
    await start()
    openProjectPlugins('local', 'S1')
    await settle()
    expect(textOf('plugins-error')).toBe('Something went wrong; see logs/core.log.')
    expect(textOf('plugins-retry')).toBe('Try again')
    await press('plugins-retry')
    expect(has('plugins-error')).toBe(false)
    expect(names()).toEqual(['jira'])
  })

  it('that is empty: the way to the Plugins dialog', async () => {
    await openWith({ plugins: [] })
    expect(textOf('no-project-plugins')).toBe('No plugins are installed from the Hub on this computer.')
    expect(has('plugin-search')).toBe(false)
    answer('GET /api/plugins/hub', 'pending')
    expect(textOf('open-plugins')).toBe('Open Plugins')
    await press('open-plugins')
    expect(textOf('settings-heading')).toBe('Plugins')
    expect(ui.machine).toBe('local')
  })

  it("that is empty on another machine: that machine's", async () => {
    answer(REMOTE_LIST, listed({ plugins: [] }))
    await start(machine('a'))
    openProjectPlugins('a', 'S1')
    await settle()
    expect(textOf('no-project-plugins')).toBe('No plugins are installed from the Hub on box-a.')
    answer(`GET ${REMOTE}/plugins`, 'pending')
    await press('open-plugins')
    expect([ui.dialog, ui.section]).toEqual(['settings', 'plugins'])
    expect(ui.machine).toBe('a')
  })
})

describe("a plugin's row", () => {
  it.each<[string, Partial<ProjectPlugin>, boolean, string]>([
    ['on by default', { default: 'on' }, true, 'Default'],
    ['off by default', { default: 'off' }, false, 'Default'],
    ['turned on', { default: 'off', set: true }, true, 'Set for this project'],
    ['turned off', { default: 'on', set: false }, false, 'Set for this project'],
  ])('%s', async (_, over, on, setting) => {
    await openWith({
      plugins: [plugin('jira', { version: '1.12.1', description: 'Reads <b>tickets</b>', ...over })],
    })
    expect(inRow('jira', 'plugin-name')).toEqual(['jira'])
    expect(inRow('jira', 'plugin-version')).toEqual(['1.12.1'])
    // Words from outside are text, not HTML.
    expect(inRow('jira', 'plugin-description')).toEqual(['Reads <b>tickets</b>'])
    expect(isOn('jira')).toBe(on)
    expect(switchOf('jira').attributes('aria-label')).toBe('jira')
    expect(switchOf('jira').element.disabled).toBe(false)
    expect(inRow('jira', 'plugin-setting')).toEqual([setting])
    expect(inRow('jira', 'plugin-use-default')).toEqual(over.set === undefined ? [] : ['Use default'])
    expect(inRow('jira', 'plugin-why')).toEqual([])
  })
})

describe('why a plugin cannot be switched', () => {
  const agent = { id: 'A1', name: 'work', available: false, reason: 'not signed in', error: 'it crashed' }
  it.each<[Blocked, string]>([
    ['unavailable', "work isn't available: not signed in"],
    ['unknown', "work isn't available: it crashed"],
    ['outside', 'Installed outside the Hub'],
    ['cant_use', "work can't use this plugin's MCP server."],
    ['not_installed', 'Not installed in this agent yet. Turn it on in Plugins first.'],
    ['off_in_agent', 'Turned off inside this agent. Turn it off and on in Plugins to reset it.'],
    ['excluded', "This project's .agents/plugins.json turns it off."],
    ['unreadable', "Couldn't read this plugin. Remove it in Plugins and install it again."],
  ])('%s', async (blocked, why) => {
    await openWith({ agent, plugins: [plugin('jira', { blocked }), plugin('docs', { blocked, set: true })] })
    for (const name of ['jira', 'docs']) {
      expect(switchOf(name).element.disabled).toBe(true)
      expect(isOn(name)).toBe(false)
      expect(inRow(name, 'plugin-why')).toEqual([why])
    }
    expect(useDefault('jira').exists()).toBe(false)
    answer(`PUT ${PLUGINS}/docs`, changedTo(null, false))
    await useDefault('docs').trigger('click')
    await settle()
    expect(bodies()).toEqual([{ on: null }])
    expect(inRow('docs', 'plugin-setting')).toEqual(['Default'])
  })
})

describe('switches a plugin', () => {
  it('once the core did', async () => {
    await openWith()
    const slow = later()
    answer(JIRA, slow.reply)
    await switchOf('jira').trigger('click')
    expect(bodies()).toEqual([{ on: false }])
    expect(switchOf('jira').attributes('aria-busy')).toBe('true')
    // Not disabled: that would take the focus from it in some browsers.
    expect(switchOf('jira').element.disabled).toBe(false)
    expect(isOn('jira')).toBe(true)
    expect(inRow('jira', 'plugin-setting')).toEqual(['Default'])
    slow.give(changedTo(false, true))
    await settle()
    expect(switchOf('jira').attributes('aria-busy')).toBeUndefined()
    expect(isOn('jira')).toBe(false)
    expect(inRow('jira', 'plugin-setting')).toEqual(['Set for this project'])
  })

  it('and says why it could not', async () => {
    await openWith()
    const again = later()
    answer(JIRA, error(500, 'INTERNAL', 'disk <b>full</b>'), again.reply)
    await switchOf('jira').trigger('click')
    await settle()
    expect(isOn('jira')).toBe(true)
    expect(inRow('jira', 'plugin-setting')).toEqual(['Default'])
    expect(inRow('jira', 'plugin-failure')).toEqual(["Couldn't save: disk <b>full</b>"])

    await switchOf('jira').trigger('click')
    expect(inRow('jira', 'plugin-failure')).toEqual([])
    expect(bodies()).toEqual([{ on: false }, { on: false }])
    again.give(changedTo(false, false))
    await settle()
    expect(isOn('jira')).toBe(false)
  })

  it('and reads all again when it was removed meanwhile', async () => {
    await openWith({ plugins: [plugin('jira'), plugin('docs')] })
    answer(JIRA, error(404, 'NOT_FOUND', 'Not found.'))
    answer(LIST, listed({ plugins: [plugin('docs')] }))
    await switchOf('jira').trigger('click')
    await settle()
    expect(names()).toEqual(['docs'])
    expect(has('plugin-failure')).toBe(false)
  })
})

it('goes back to the default', async () => {
  await openWith({ plugins: [plugin('docs'), plugin('jira', { default: 'on', set: false })] })
  const slow = later()
  answer(JIRA, slow.reply)
  useDefault('jira').element.focus()
  await useDefault('jira').trigger('click')
  await useDefault('jira').trigger('click')
  expect(bodies()).toEqual([{ on: null }])
  expect(document.activeElement).toBe(useDefault('jira').element)
  slow.give(changedTo(null, false))
  await settle()
  expect(inRow('jira', 'plugin-setting')).toEqual(['Default'])
  expect(useDefault('jira').exists()).toBe(false)
  expect(isOn('jira')).toBe(true)
  expect(document.activeElement).toBe(switchOf('jira').element)
})

it('goes back to the default: with the switch disabled, the row has the focus', async () => {
  await openWith({ plugins: [plugin('jira', { set: true, blocked: 'excluded' })] })
  answer(JIRA, changedTo(null, false))
  useDefault('jira').element.focus()
  await useDefault('jira').trigger('click')
  await settle()
  await vi.waitFor(() => expect(document.activeElement).toBe(row('jira').element))
})

describe('search', () => {
  it('in names and descriptions, whatever the case', async () => {
    await openWith({
      plugins: [
        plugin('jira', { description: 'Reads tickets' }),
        plugin('docs', { description: 'Writes for JIRA' }),
        plugin('linear'),
      ],
    })
    const field = dialog().get('[data-test=plugin-search]')
    await field.setValue(' Jira ')
    expect(names()).toEqual(['jira', 'docs'])
    await field.setValue('TICK')
    expect(names()).toEqual(['jira'])
    await field.setValue('zzz')
    expect(names()).toEqual([])
    expect(textOf('no-plugins-match')).toBe('No plugins match "zzz".')
  })

  it('starts with what it was opened with', async () => {
    answer(LIST, listed({ plugins: [plugin('jira'), plugin('docs')] }))
    await start()
    openProjectPlugins('local', 'S1', 'doc')
    await settle()
    expect(dialog().get<HTMLInputElement>('[data-test=plugin-search]').element.value).toBe('doc')
    expect(names()).toEqual(['docs'])
  })
})

it('rows stay where they are', async () => {
  await openWith({ plugins: [plugin('b'), plugin('c'), plugin('a')] })
  await change({ plugins: [plugin('a'), plugin('new'), plugin('b', { set: true }), plugin('c')] })
  expect(names()).toEqual(['b', 'c', 'a', 'new'])
})

it('without a project', async () => {
  await openWith({
    project: null,
    projectError: 'fatal: <b>dubious</b> ownership',
    plugins: [plugin('jira'), plugin('docs', { default: 'off' })],
  })
  expect(textOf('project-unknown')).toBe(
    "Couldn't tell which project this folder belongs to: fatal: <b>dubious</b> ownership",
  )
  expect(textOf('project-place')).toBe('work')
  for (const name of ['jira', 'docs']) expect(switchOf(name).element.disabled).toBe(true)
  expect([isOn('jira'), isOn('docs')]).toEqual([true, false])
  expect(has('plugin-setting')).toBe(false)
})

describe('a machine that cannot be asked', () => {
  it.each<[string, Partial<MachineView>, string]>([
    ['offline', { state: 'offline', reason: 'unreachable' }, 'box-a is offline. Reconnect it in Machines.'],
    [
      'another API',
      { compatible: false, remoteVersion: '0.2.0' },
      "Version doesn't match: this Hub 0.8.0, the machine 0.2.0",
    ],
    [
      'too old',
      { features: ['files', 'plugins'], remoteVersion: '0.14.0' },
      'box-a runs Hub 0.14.0. Update it in Machines to manage its plugins.',
    ],
  ])('%s', async (_, over, why) => {
    await start(machine('a', over))
    openProjectPlugins('a', 'S1')
    await settle()
    expect(textOf('plugins-notice')).toBe(why)
    expect(has('project-plugin-manager')).toBe(false)
    expect(asked('/plugins')).toEqual([])
  })

  it('goes offline and comes back', async () => {
    answer(REMOTE_LIST, listed())
    await start(machine('a'))
    openProjectPlugins('a', 'S1')
    await settle()
    expect(names()).toEqual(['jira'])
    event('machine.state', machine('a', { state: 'offline' }))
    await settle()
    expect(textOf('plugins-notice')).toBe('box-a is offline. Reconnect it in Machines.')
    expect(names()).toEqual([])

    answer(REMOTE_LIST, listed({ plugins: [plugin('docs')] }))
    event('machine.state', machine('a'))
    await settle()
    expect(has('plugins-notice')).toBe(false)
    expect(names()).toEqual(['docs'])
  })
})

describe('closes', () => {
  it('when the conversation is gone', async () => {
    await openWith()
    event('session.removed', {}, { session: 'S1' })
    await settle()
    expect(ui.dialog).toBe('none')
  })

  it('when its machine is gone', async () => {
    answer(REMOTE_LIST, listed())
    await start(machine('a'))
    openProjectPlugins('a', 'S1')
    await settle()
    event('machine.removed', { id: 'a' })
    await settle()
    expect(ui.dialog).toBe('none')
  })
})

it('reads again when the conversation runs again', async () => {
  await openWith()
  event('session.state', { state: 'ended' }, { session: 'S1' })
  await settle()
  const before = asked(PLUGINS).length
  event('session.state', { state: 'running' }, { session: 'S1' })
  await settle()
  expect(asked(PLUGINS)).toHaveLength(before + 1)
})

/** S1 is `over` now. */
async function sessionNow(over: Partial<Session>) {
  event('session.updated', { ...S1, ...over }, { session: 'S1' })
  await settle()
}
const restart = () => dialog().find<HTMLButtonElement>('[data-test=restart-conversation]')
const pressRestart = async () => {
  restart().element.focus()
  await restart().trigger('click')
  await settle()
}
const posts = () => calls.filter((c) => c.method === 'POST').map((c) => c.path)
const END = 'POST /api/sessions/S1/end'
const RESUME = 'POST /api/sessions/S1/resume'

describe('offers a restart', () => {
  it('only while the conversation runs with other switches', async () => {
    await openWith()
    expect(dialog().find('footer').exists()).toBe(false)
    answer(JIRA, changedTo(false, true), changedTo(null, false))
    await switchOf('jira').trigger('click')
    await settle()
    expect(textOf('restart-text')).toBe('Restart this conversation to use the change.')
    expect(restart().text()).toBe('Restart conversation')
    expect(restart().element.disabled).toBe(false)
    expect(has('restart-why')).toBe(false)
    // As it was started with: nothing to use.
    await useDefault('jira').trigger('click')
    await settle()
    expect(dialog().find('footer').exists()).toBe(false)
  })

  it('not once it has ended', async () => {
    await openWith({ restart: true })
    expect(restart().exists()).toBe(true)
    await sessionNow({ state: 'ended' })
    expect(restart().exists()).toBe(false)
  })
})

it('when it cannot restart', async () => {
  await openWith({ restart: true })
  const why = () => (has('restart-why') ? textOf('restart-why') : null)
  const task = { id: 't1', kind: 'command', title: 'x' }
  const request = { requestId: 'r1', kind: 'permission', title: 'Run', body: null, options: [] }
  const steps: [() => void, string | null][] = [
    [() => event('session.turn_started', {}, { session: 'S1' }), 'Wait until the agent has finished.'],
    [() => event('session.request', request, { session: 'S1' }), "Answer the agent's question first."],
    [
      () => {
        event('session.request_closed', { requestId: 'r1', outcome: 'answered' }, { session: 'S1' })
        event('session.turn_ended', { reason: 'done' }, { session: 'S1' })
      },
      null,
    ],
    [() => void sessionNow({ background: [task] as never }), 'Stop the background tasks first.'],
    [() => void sessionNow({}), null],
    [
      () => event('session.prompt_queued', { queueId: 'p1', text: 'x' }, { session: 'S1' }),
      'Messages are still waiting to be sent.',
    ],
  ]
  for (const [happen, text] of steps) {
    happen()
    await settle()
    expect(why()).toBe(text)
    expect(restart().element.disabled).toBe(text !== null)
  }
})

it('restarts the conversation', async () => {
  await openWith({ restart: true })
  const resuming = later()
  answer(END, { status: 202, body: {} })
  answer(RESUME, resuming.reply)
  await pressRestart()
  expect(restart().text()).toBe('Restarting…')
  expect(posts()).toEqual(['/api/sessions/S1/end'])
  // It waits without losing the focus.
  expect(restart().element.disabled).toBe(false)
  expect(restart().attributes('aria-disabled')).toBe('true')
  await restart().trigger('click')
  await sessionNow({ state: 'ended' })
  expect(posts()).toEqual(['/api/sessions/S1/end', '/api/sessions/S1/resume'])
  expect(restart().text()).toBe('Restarting…')
  expect(document.activeElement).toBe(restart().element)

  const again = later()
  answer(LIST, again.reply)
  const reads = asked(PLUGINS).length
  resuming.give({ status: 200, body: S1 })
  await settle()
  expect(asked(PLUGINS)).toHaveLength(reads + 1)
  expect(dialog().find('footer').exists()).toBe(false)
  expect(document.activeElement).toBe(
    dialog().get(`button[aria-label=${texts.close}]`).element,
  )
  again.give(listed({ plugins: [plugin('jira', { set: true })] }))
  await settle()
  expect(inRow('jira', 'plugin-setting')).toEqual(['Set for this project'])
  expect(dialog().find('footer').exists()).toBe(false)
})

describe('a restart that fails', () => {
  it('to end it: it runs on, and can be restarted', async () => {
    await openWith({ restart: true })
    answer(END, error(502, 'AGENT_FAILED', 'it <b>hangs</b>'))
    await pressRestart()
    expect(textOf('restart-error')).toBe("Couldn't restart: it <b>hangs</b>")
    expect(has('restart-text')).toBe(false)
    expect(restart().text()).toBe('Restart conversation')
    expect(posts()).toEqual(['/api/sessions/S1/end'])
  })

  it('to resume it: tried again, it is only resumed', async () => {
    await openWith({ restart: true })
    answer(END, { status: 202, body: {} })
    answer(RESUME, error(424, 'AGENT_START_FAILED', 'boom'), { status: 200, body: S1 })
    await pressRestart()
    await sessionNow({ state: 'ended' })
    expect(textOf('restart-error')).toBe("Couldn't restart: boom")
    expect(restart().text()).toBe('Try again')
    calls.length = 0
    answer(LIST, listed())
    await pressRestart()
    expect(posts()).toEqual(['/api/sessions/S1/resume'])
    expect(dialog().find('footer').exists()).toBe(false)
  })
})

describe('where the focus goes', () => {
  const input = () => wrapper.get<HTMLTextAreaElement>('[data-test=chat-input]')
  const close = async () => {
    await dialog().get(`button[aria-label=${texts.close}]`).trigger('click')
    await settle()
  }
  /** Opened with the command, sent with `how`. */
  async function openTyped(how: () => Promise<void>) {
    answer(LIST, listed({ restart: true }))
    await start()
    await input().setValue('/plugins')
    await how()
    await settle()
    expect(ui.dialog).toBe('projectPlugins')
  }
  const withSend = async () => {
    const send = wrapper.get<HTMLButtonElement>('[data-test=send]')
    send.element.focus()
    await send.trigger('click')
  }

  it('to the field', async () => {
    await openTyped(withSend)
    await close()
    expect(document.activeElement).toBe(input().element)
  })

  it('to the field, a new one once restarted', async () => {
    await openTyped(() => input().trigger('keydown', { key: 'Enter' }))
    const before = input().element
    answer(END, { status: 202, body: {} })
    answer(RESUME, { status: 200, body: S1 })
    await pressRestart()
    await sessionNow({ state: 'ended' })
    await vi.waitFor(() => expect(input().element).not.toBe(before))
    await close()
    expect(document.activeElement).toBe(input().element)
  })

  it('to Resume conversation, once it has ended', async () => {
    await openTyped(withSend)
    await sessionNow({ state: 'ended' })
    await close()
    expect(document.activeElement).toBe(
      wrapper.get(`button[aria-label="${texts.resumeConversation}"]`).element,
    )
  })

  it('to the field, also after the Plugins dialog', async () => {
    answer(LIST, listed({ plugins: [] }))
    await start()
    await input().setValue('/plugins')
    await withSend()
    await settle()
    answer('GET /api/plugins/hub', 'pending')
    await press('open-plugins')
    expect([ui.dialog, ui.section]).toEqual(['settings', 'plugins'])
    await close()
    expect(document.activeElement).toBe(input().element)
  })
})

it('forgets the conversation and the search once closed', async () => {
  await openWith()
  ui.query = 'x'
  await dialog().get(`button[aria-label=${texts.close}]`).trigger('click')
  expect(ui).toMatchObject({ dialog: 'none', machine: 'local', session: null, query: '' })
})
