// Services of Settings (PRD-72): the services and their tools, what the agents may do with each, and
// signing in and out.
import { describe, expect, it, vi } from 'vitest'
import type { Service, ServiceTool } from '../src/services'
import { closeDialog, openSettings } from '../src/ui'
import {
  answer,
  calls,
  error,
  later,
  lastSocket,
  open,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const ok = (body: unknown) => ({ status: 200, body })
const CANT_REACH = "Can't reach the Hub. Check that it is running, then try again."

const tool = (name: string, over: Partial<ServiceTool> = {}): ServiceTool => ({
  name,
  title: null,
  description: `What ${name} does`,
  readOnly: false,
  setting: 'allow',
  unusable: null,
  ...over,
})
const OFF: Service = {
  id: 'jira',
  name: 'Jira',
  about: 'Read and change Jira issues',
  state: 'off',
  problem: null,
  account: null,
  sites: [],
  listedAt: null,
  listProblem: null,
  tools: [],
}
const connected = (over: Partial<Service> = {}): Service => ({
  ...OFF,
  state: 'connected',
  account: 'me@example.com',
  sites: ['example.atlassian.net', 'other.atlassian.net'],
  listedAt: Math.floor(Date.now() / 1000) - 5 * 60,
  tools: [
    tool('addComment', { title: 'Add a comment' }),
    tool('getIssue', { title: 'Get an issue', readOnly: true }),
    tool('search', { readOnly: true }),
    tool('editIssue'),
  ],
  ...over,
})
const list = (...services: Service[]) => ok({ services })

let seq = 0
async function send(type: string, data: unknown = {}, machine = 'local') {
  lastSocket().serverSend({ machine, seq: ++seq, type, session: null, data })
  await settle()
}
const BOX = 'M1'
/** Signed in on `/` with the events connected and what `GET /api/services` answers. */
async function start(...answers: Parameters<typeof answer>[1][]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/services', ...answers)
  await open('/')
  await hello()
  calls.length = 0
}
async function hello() {
  seq = 0
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: { [BOX]: 'R1' } },
  })
  await settle()
}
const byTest = (test: string) => wrapper.find(`[data-test=${test}]`)
const has = (test: string) => byTest(test).exists()
const press = async (test: string) => {
  await wrapper.get(`[data-test=${test}]`).trigger('click')
  await settle()
}
async function show(...answers: Parameters<typeof answer>[1][]) {
  await start(...answers)
  await press('settings')
  await press('settings-nav-services')
}
const sent = (method: string, path: string) =>
  calls.filter((c) => c.method === method && c.path === path)
const reads = () => sent('GET', '/api/services').length
const refreshes = () => sent('POST', '/api/services/refresh').length
const card = () => wrapper.get('[data-test=service-jira]')
const cardButton = () => card().get('[data-test=service-button]')
const toolNames = (group: string) =>
  card()
    .findAll(`[data-test=service-tools-${group}] [data-test=tool-name]`)
    .map((t) => t.text())

describe('the page', () => {
  it('is not listed while there are none', async () => {
    const parts = () => wrapper.findAll('nav[aria-label=Settings] button').map((b) => b.text())
    const others = [
      'This device',
      'Agents',
      'System prompt',
      'Plugins',
      'Variables',
      'Machines',
      'Devices',
    ]

    await start(list())
    openSettings('agents')
    await settle()
    expect(reads()).toBe(1)
    expect(parts()).toEqual(others)

    for (const failure of [error(500, 'INTERNAL', 'No.'), 'network-error'] as const) {
      closeDialog()
      await settle()
      answer('GET /api/services', failure)
      await press('settings')
      expect(parts()).toEqual(others)
      expect(has('this-device-theme')).toBe(true)
      expect(has('unreachable')).toBe(false)
    }

    closeDialog()
    await settle()
    vi.useFakeTimers()
    try {
      answer('GET /api/services', 'pending')
      openSettings()
      await vi.advanceTimersByTimeAsync(10_000)
    } finally {
      vi.useRealTimers()
    }
    await settle()
    expect(parts()).toEqual(others)
    expect(has('unreachable')).toBe(false)
  })

  it('says why it could not be read', async () => {
    const reading = later()
    await start(reading.reply)
    openSettings('services')
    await settle()
    expect(byTest('services').text()).toContain('Loading services…')
    reading.give(error(500, 'INTERNAL', 'No.'))
    await settle()
    expect(byTest('services').text()).toContain(`Couldn't load services: ${CANT_REACH}`)
    expect(has('unreachable')).toBe(false)
  })

  it('a service that is not connected', async () => {
    await show(list(OFF))
    const parts = wrapper.findAll('nav[aria-label=Settings] button').map((b) => b.text())
    expect(parts.slice(parts.indexOf('Plugins'))).toEqual([
      'Plugins',
      'Services',
      'Variables',
      'Machines',
      'Devices',
    ])
    expect(byTest('settings-heading').text()).toBe('Services')
    expect(card().text()).toBe('JiraRead and change Jira issuesConnect')
  })

  it('opening it asks for the newest tools', async () => {
    await start(list(connected()))
    await press('settings')
    expect([reads(), refreshes()]).toEqual([1, 0])
    await press('settings-nav-services')
    expect([reads(), refreshes()]).toEqual([1, 1])
    await press('settings-nav-agents')
    await press('settings-nav-services')
    expect([reads(), refreshes()]).toEqual([1, 2])
  })

  it('a connected service', async () => {
    const html = '<b>bold</b> **not markdown**'
    const tools = connected().tools
    tools[0]!.description = html
    await show(list(connected({ tools })))
    expect(card().text()).toContain('Connected')
    expect(byTest('service-account').text()).toBe('Signed in as me@example.com')
    expect(byTest('service-sites').text()).toBe('Sites: example.atlassian.net, other.atlassian.net')
    expect(cardButton().text()).toBe('Disconnect')
    expect(card().findAll('h5').map((h) => h.text())).toEqual(['Read', 'Write'])
    expect(toolNames('read')).toEqual(['Get an issue', 'search'])
    expect(toolNames('write')).toEqual(['Add a comment', 'editIssue'])
    const description = card().get('[data-test=service-tools-write] [data-test=tool-description]')
    expect(description.text()).toBe(html)
    expect(description.element.children).toHaveLength(0)
  })

  it('a sign-in that no longer works', async () => {
    const problem = 'Jira says this sign-in is no longer valid.'
    await show(list(connected({ state: 'signInAgain', problem })))
    expect(byTest('service-problem').text()).toBe(problem)
    expect(has('service-state')).toBe(false)
    expect(cardButton().text()).toBe('Sign in again')
    expect(toolNames('read')).toHaveLength(2)
  })

  it('a list that could not be updated', async () => {
    const listProblem = 'Jira did not answer.'
    await show(list(connected({ listProblem })))
    expect(byTest('service-list-problem').text()).toBe(
      "Couldn't update the tools: Jira did not answer. These are from 5m ago.",
    )
    expect(toolNames('write')).toHaveLength(2)

    answer('GET /api/services', list(connected({ listProblem, listedAt: null, tools: [] })))
    await send('services.changed')
    expect(byTest('service-list-problem').text()).toBe(
      "Couldn't update the tools: Jira did not answer.",
    )
  })

  it('a tool no agent can use', async () => {
    const tools = [
      tool('bad name', { unusable: 'badName' }),
      tool('same', { unusable: 'sameName' }),
      tool('fine'),
    ]
    await show(list(connected({ tools })))
    const rows = card().findAll('[data-test=service-tool]')
    expect(rows[0]!.get('[data-test=tool-unusable]').text()).toBe(
      "Agents can't use this tool: its name is too long or has characters they don't take.",
    )
    expect(rows[1]!.get('[data-test=tool-unusable]').text()).toBe(
      "Agents can't use this tool: another one has the same name.",
    )
    expect(rows[2]!.find('[data-test=tool-unusable]').exists()).toBe(false)
  })

  it('follows the changes', async () => {
    await show(list(OFF))
    answer('GET /api/services', list(connected()))
    await send('services.changed', {}, BOX)
    expect(reads()).toBe(1)
    await send('services.changed')
    expect(reads()).toBe(2)
    expect(cardButton().text()).toBe('Disconnect')

    answer('GET /api/services', list(OFF))
    await send('resync')
    expect(reads()).toBe(3)
    expect(cardButton().text()).toBe('Connect')

    closeDialog()
    await settle()
    await send('services.changed')
    expect(reads()).toBe(3)
  })

  it('an answer that comes late does not take the place of a newer one', async () => {
    const old = later()
    await show(list(OFF))
    answer('GET /api/services', old.reply, list(connected()))
    await send('services.changed')
    await send('services.changed')
    old.give(list(OFF))
    await settle()
    expect(cardButton().text()).toBe('Disconnect')
  })

  it('says what it covers', async () => {
    await show(list(OFF))
    expect(byTest('services-notes').findAll('p').map((p) => p.text())).toEqual([
      'New tools reach a conversation when you start it, resume it or type /reload in it. Turning a tool off works at once.',
      'This only covers the tools the Hub gives your agents. Programs on your computer, such as jira-cli, are not affected.',
    ])
  })
})
