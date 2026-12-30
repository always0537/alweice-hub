// Services of Settings (PRD-72): the services and their tools, what the agents may do with each, and
// signing in and out.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { lockNow, markUnlocked, resetLock } from '../src/lock'
import { browser, resetServices, type Service, type ServiceTool } from '../src/services'
import { resetSession, session } from '../src/session'
import { closeDialog, openSettings, ui } from '../src/ui'
import {
  answer,
  calls,
  error,
  later,
  lastSocket,
  open,
  router,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()
afterEach(() => vi.restoreAllMocks())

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
/** As `show`, with the tools shown. */
async function showTools(...answers: Parameters<typeof answer>[1][]) {
  await show(...answers)
  await press('service-tools-button')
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
    await showTools(list(connected({ tools })))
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
    await showTools(list(connected({ state: 'signInAgain', problem })))
    expect(byTest('service-problem').text()).toBe(problem)
    expect(has('service-state')).toBe(false)
    expect(cardButton().text()).toBe('Sign in again')
    expect(toolNames('read')).toHaveLength(2)
  })

  it('a list that could not be updated', async () => {
    const listProblem = 'Jira did not answer.'
    await showTools(list(connected({ listProblem })))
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
    await showTools(list(connected({ tools })))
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
    const tips = byTest('services').findAll('[data-test=info-tip]')
    expect(tips.map((tip) => tip.attributes('aria-label'))).toEqual(['About services', 'About Jira'])
    const panel = card().get('[data-test=info-panel]')
    expect(panel.text()).toBe('Read and change Jira issues')
  })
})

describe('the list of the tools', () => {
  const toolsButton = () => card().get<HTMLElement>('[data-test=service-tools-button]')
  const isOpen = () => toolsButton().attributes('aria-expanded')
  const groups = () => card().findAll('h5').map((h) => h.text())

  it('the tools show when asked for', async () => {
    await show(list(connected()))
    expect(toolsButton().text()).toBe('Tools (4)')
    expect(isOpen()).toBe('false')
    expect(has('service-tool')).toBe(false)
    await press('service-tools-button')
    expect(isOpen()).toBe('true')
    expect(groups()).toEqual(['Read', 'Write'])
    await press('service-tools-button')
    expect(isOpen()).toBe('false')
    expect(groups()).toEqual([])
  })

  it('an update does not open or close the tools', async () => {
    const withMore = (n: number) => {
      const service = connected()
      for (let i = 0; i < n; i++) service.tools.push(tool(`more${i}`))
      return list(service)
    }
    await show(list(connected()))
    answer('GET /api/services', withMore(1))
    await send('services.changed')
    expect([toolsButton().text(), isOpen()]).toEqual(['Tools (5)', 'false'])

    await press('service-tools-button')
    toolsButton().element.focus()
    const focused = document.activeElement
    answer('GET /api/services', withMore(2))
    await send('services.changed')
    expect([toolsButton().text(), isOpen()]).toEqual(['Tools (6)', 'true'])
    expect(toolNames('write')).toContain('more1')
    expect(document.activeElement).toBe(focused)
    expect(focused).toBe(toolsButton().element)
  })

  it('without tools there is no button', async () => {
    await show(list(OFF))
    expect(has('service-tools-button')).toBe(false)
    const listProblem = 'Jira did not answer.'
    answer('GET /api/services', list(connected({ tools: [], listedAt: null, listProblem })))
    await send('services.changed')
    expect(has('service-tools-button')).toBe(false)
    expect(byTest('service-list-problem').text()).toBe(
      "Couldn't update the tools: Jira did not answer.",
    )
    answer('GET /api/services', list(connected({ listProblem })))
    await send('services.changed')
    expect(isOpen()).toBe('false')
    expect(has('service-list-problem')).toBe(true)
  })
})

describe('what agents may do with a tool', () => {
  const TOOLS = '/api/services/jira/tools'
  const PUT = `PUT ${TOOLS}`
  const sets = () => sent('PUT', TOOLS).map((c) => JSON.parse(c.body!))
  /** Its three buttons, by the name they are given. */
  const group = (name: string) => card().get(`[role=group][aria-label="${name}"]`)
  const pressed = (name: string) =>
    group(name)
      .findAll('button[aria-pressed=true]')
      .map((b) => b.text())
  async function choose(name: string, setting: string) {
    await group(name)
      .findAll('button')
      .find((b) => b.text() === setting)!
      .trigger('click')
    await settle()
  }
  /** Connected, with these settings instead of `allow`. */
  const withSettings = (settings: Record<string, ServiceTool['setting']>) => {
    const service = connected()
    for (const t of service.tools) t.setting = settings[t.name] ?? 'allow'
    return service
  }

  it('changing one tool', async () => {
    await showTools(list(connected()))
    expect(group('search').findAll('button').map((b) => b.text())).toEqual([
      'Off',
      'Ask first',
      'Allow',
    ])
    const saving = later()
    answer(PUT, saving.reply)
    await choose('Add a comment', 'Ask first')
    expect(pressed('Add a comment')).toEqual(['Ask first'])
    expect(sets()).toEqual([{ set: { addComment: 'ask' } }])

    saving.give(ok({ ...withSettings({ addComment: 'ask' }), account: 'you@example.com' }))
    await settle()
    expect(pressed('Add a comment')).toEqual(['Ask first'])
    expect(byTest('service-account').text()).toBe('Signed in as you@example.com')
    expect(reads()).toBe(1)

    await choose('Add a comment', 'Ask first')
    expect(sets()).toHaveLength(1)
  })

  it('changing a whole group', async () => {
    await showTools(list(withSettings({ search: 'off' })))
    expect(pressed('All read tools')).toEqual([])
    expect(pressed('All write tools')).toEqual(['Allow'])
    answer(PUT, ok(withSettings({ search: 'ask', getIssue: 'ask' })))
    await choose('All read tools', 'Ask first')
    expect(sets()).toEqual([{ set: { getIssue: 'ask', search: 'ask' } }])
    expect(pressed('All read tools')).toEqual(['Ask first'])
    expect([pressed('Get an issue'), pressed('search')]).toEqual([['Ask first'], ['Ask first']])
    expect(pressed('All write tools')).toEqual(['Allow'])
  })

  it('a change that fails', async () => {
    await showTools(list(connected()))
    answer(PUT, error(400, 'BAD_REQUEST', 'Jira has no tool "search".'))
    await choose('search', 'Off')
    expect(pressed('search')).toEqual(['Allow'])
    expect(byTest('service-error').text()).toBe('Jira has no tool "search".')

    answer(PUT, 'pending')
    vi.useFakeTimers()
    try {
      await group('search').get('[data-test=tool-off]').trigger('click')
      expect(pressed('search')).toEqual(['Off'])
      expect(has('service-error')).toBe(false)
      await vi.advanceTimersByTimeAsync(10_000)
    } finally {
      vi.useRealTimers()
    }
    await settle()
    expect(pressed('search')).toEqual(['Allow'])
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(has('unreachable')).toBe(false)

    answer(PUT, error(500, 'INTERNAL', 'The Hub could not save it.'))
    await choose('search', 'Off')
    expect(byTest('service-error').text()).toBe('The Hub could not save it.')
    expect(has('unreachable')).toBe(false)
  })

  it('a change under way is not undone', async () => {
    await showTools(list(connected()))
    const [first, second] = [later(), later()]
    answer(PUT, first.reply, second.reply)
    await choose('search', 'Off')
    await send('services.changed')
    expect(reads()).toBe(2)
    expect(pressed('search')).toEqual(['Off'])

    // One after another, so that the core ends with the last.
    await choose('search', 'Ask first')
    expect(sets()).toEqual([{ set: { search: 'off' } }])
    first.give(ok(withSettings({ search: 'off' })))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
    expect(sets()).toEqual([{ set: { search: 'off' } }, { set: { search: 'ask' } }])
    second.give(ok(withSettings({ search: 'ask' })))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
  })

  it('a failure of a choice made again since is not told', async () => {
    await showTools(list(connected()))
    const first = later()
    answer(PUT, first.reply, ok(withSettings({ search: 'ask' })))
    await choose('search', 'Off')
    await choose('search', 'Ask first')
    first.give(error(500, 'INTERNAL', 'The Hub could not save it.'))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
    expect(has('service-error')).toBe(false)
  })

  it('an old reading does not undo a change, nor its answer a newer reading', async () => {
    await showTools(list(connected()))
    const [reading, saving] = [later(), later()]
    answer('GET /api/services', reading.reply)
    await send('services.changed')
    answer(PUT, saving.reply)
    await choose('search', 'Off')
    saving.give(ok(withSettings({ search: 'off' })))
    await settle()
    reading.give(list(connected()))
    await settle()
    expect(pressed('search')).toEqual(['Off'])

    const late = later()
    answer(PUT, late.reply)
    await choose('search', 'Ask first')
    const newer = withSettings({ search: 'ask' })
    newer.tools.push(tool('brandNew'))
    answer('GET /api/services', list(newer))
    await send('services.changed')
    late.give(ok(withSettings({ search: 'ask' })))
    await settle()
    expect(pressed('search')).toEqual(['Ask first'])
    expect(toolNames('write')).toContain('brandNew')
  })

  it('an update leaves the rows alone', async () => {
    await showTools(list(connected()))
    const rows = () => card().findAll('[data-test=service-tool]').map((r) => r.element)
    const before = rows()
    const button = group('search').get('[data-test=tool-ask]').element as HTMLElement
    button.focus()
    const more = connected()
    more.tools.unshift(tool('aFirst', { readOnly: true }))
    answer('GET /api/services', list(more))
    await send('services.changed')
    expect(toolNames('read')).toEqual(['aFirst', 'Get an issue', 'search'])
    expect(rows().filter((r) => !before.includes(r))).toHaveLength(1)
    expect(rows()).toEqual(expect.arrayContaining(before))
    expect(document.activeElement).toBe(button)
  })
})

const PAGE = 'https://auth.example.com/authorize?state=S'
const ADDRESS = '/services/callback?state=S&code=C'
const CONNECT = '/api/services/jira/connect'
const CALLBACK = '/api/services/callback'
const isDisabled = () => cardButton().attributes('disabled') !== undefined
/** Runs `what` and then `ms` of a faked clock. */
async function after(ms: number, what: () => Promise<unknown>) {
  vi.useFakeTimers()
  try {
    await what()
    await vi.advanceTimersByTimeAsync(ms)
  } finally {
    vi.useRealTimers()
  }
  await settle()
}

/** Leaves the page: the next one in this tab has only what the browser keeps. */
function leave() {
  wrapper.unmount()
  closeDialog()
  resetSession()
  resetLock()
  resetServices()
  calls.length = 0
}

describe('signing in', () => {
  it('connecting', async () => {
    const opened = vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(OFF))
    answer(`POST ${CONNECT}`, error(424, 'SERVICE_FAILED', 'Jira did not answer.'))
    await press('service-button')
    expect(byTest('service-error').text()).toBe('Jira did not answer.')
    expect(isDisabled()).toBe(false)

    answer(`POST ${CONNECT}`, 'pending')
    await after(40_000, async () => {
      await cardButton().trigger('click')
      expect(has('service-error')).toBe(false)
      await vi.advanceTimersByTimeAsync(39_000)
      expect(isDisabled()).toBe(true)
    })
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(has('unreachable')).toBe(false)
    expect(isDisabled()).toBe(false)
    expect(opened).not.toHaveBeenCalled()

    const connecting = later()
    answer(`POST ${CONNECT}`, connecting.reply)
    await press('service-button')
    expect(isDisabled()).toBe(true)
    connecting.give(ok({ url: PAGE }))
    await settle()
    expect(sent('POST', CONNECT).at(-1)!.body).toBe('{}')
    expect(opened.mock.calls).toEqual([[PAGE]])
    expect(isDisabled()).toBe(true)
  })

  it('can be started again when the page was not left, or is shown again', async () => {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(OFF))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    window.dispatchEvent(new Event('beforeunload', { cancelable: true }))
    await vi.waitFor(() => expect(sent('POST', CONNECT)).toHaveLength(1))
    expect(isDisabled()).toBe(true)

    const asked = new Event('beforeunload', { cancelable: true })
    asked.preventDefault()
    window.dispatchEvent(asked)
    await vi.waitFor(() => expect(isDisabled()).toBe(false))

    await press('service-button')
    expect(isDisabled()).toBe(true)
    window.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: true }))
    await settle()
    expect(isDisabled()).toBe(false)
  })

  it('can be started again when the sign-in page did not come', async () => {
    const navigation = new EventTarget()
    vi.stubGlobal('navigation', navigation)
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(OFF))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    expect(isDisabled()).toBe(true)
    navigation.dispatchEvent(new Event('navigateerror'))
    await settle()
    expect(isDisabled()).toBe(false)

    await after(40_000, async () => {
      await cardButton().trigger('click')
      await vi.advanceTimersByTimeAsync(39_000)
      expect(isDisabled()).toBe(true)
    })
    expect(isDisabled()).toBe(false)
  })

  it('says what to do when the address is not allowed', async () => {
    const origin = vi.spyOn(browser, 'origin')
    for (const here of ['http://localhost:7801', 'http://127.0.0.1:7801']) {
      origin.mockReturnValue(here)
      await show(list(OFF))
      expect(has('service-address')).toBe(false)
      leave()
    }
    origin.mockReturnValue('https://hub.example.com')
    await show(list(OFF))
    expect(byTest('service-address').text()).toBe(
      'If Jira says this address is not allowed, open the Hub with localhost on the computer it runs on and connect there. Or ask your Jira admin to allow https://hub.example.com.',
    )
    answer('GET /api/services', list(connected()))
    await send('services.changed')
    expect(has('service-address')).toBe(false)
  })

  /** The page the service sends the browser back to, in the tab Connect was pressed in. */
  async function comeBack(address = ADDRESS, services = OFF) {
    vi.spyOn(browser, 'open').mockImplementation(() => {})
    await show(list(services))
    answer(`POST ${CONNECT}`, ok({ url: PAGE }))
    await press('service-button')
    leave()
    await open(address)
    await hello()
  }
  const callbacks = () => sent('POST', CALLBACK).map((c) => JSON.parse(c.body!))
  const isAtServices = () => [router.currentRoute.value.fullPath, ui.dialog, ui.section]

  it('coming back from the service', async () => {
    const finishing = later()
    answer(`POST ${CALLBACK}`, finishing.reply)
    await comeBack()
    expect(isAtServices()).toEqual(['/', 'settings', 'services'])
    expect(byTest('service-signing-in').text()).toBe('Signing in…')
    expect(isDisabled()).toBe(true)
    expect(callbacks()).toEqual([{ state: 'S', code: 'C' }])
    expect(reads()).toBe(1)

    answer('GET /api/services', list(connected()))
    finishing.give(ok({ service: 'jira' }))
    await settle()
    expect(reads()).toBe(2)
    expect(has('service-signing-in')).toBe(false)
    expect(cardButton().text()).toBe('Disconnect')
    expect(callbacks()).toHaveLength(1)
  })

  it('coming back from the service: 30 seconds are not too long', async () => {
    answer(`POST ${CALLBACK}`, 'pending')
    await after(30_000, () => comeBack())
    expect(has('service-signing-in')).toBe(true)
    expect(has('service-error')).toBe(false)
  })

  it('coming back from the service with an error', async () => {
    answer(`POST ${CALLBACK}`, error(424, 'SERVICE_FAILED', 'Jira said: No.'))
    await comeBack('/services/callback?state=S&error=server_error&error_description=No.')
    expect(callbacks()).toEqual([{ state: 'S', error: 'server_error', errorDescription: 'No.' }])
  })

  it('coming back while locked', async () => {
    answer(`POST ${CALLBACK}`, ok({ service: 'jira' }))
    await show(list(OFF))
    leave()
    answer('GET /api/auth/state', state(true, true, undefined, { locked: true }))
    await open(ADDRESS)
    expect(has('lock-screen')).toBe(true)
    expect(router.currentRoute.value.fullPath).toBe('/')
    expect(callbacks()).toEqual([])

    markUnlocked()
    await settle()
    expect(isAtServices()).toEqual(['/', 'settings', 'services'])
    expect(callbacks()).toEqual([{ state: 'S', code: 'C' }])
    lockNow()
    await settle()
    markUnlocked()
    await settle()
    expect(callbacks()).toHaveLength(1)
  })

  it('a sign-in that did not work', async () => {
    const over = 'This sign-in is over. Start it again.'
    for (const [reply, reason] of [
      [error(409, 'SIGN_IN_OVER', over), over],
      [error(424, 'SERVICE_FAILED', 'Jira said: No.'), 'Jira said: No.'],
      [error(409, 'SIGN_IN_CANCELLED', 'The sign-in was cancelled.'), null],
    ] as const) {
      answer(`POST ${CALLBACK}`, reply)
      await comeBack()
      expect(has('service-error') ? byTest('service-error').text() : null).toBe(reason)
      expect(has('service-signing-in')).toBe(false)
      expect(isDisabled()).toBe(false)
      leave()
    }

    answer(`POST ${CALLBACK}`, 'pending')
    await after(40_000, () => comeBack())
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(isDisabled()).toBe(false)
    expect(has('unreachable')).toBe(false)
    await send('services.changed')
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    answer('GET /api/services', list(connected()))
    await send('services.changed')
    expect(has('service-error')).toBe(false)
  })

  it('without knowing which service it was, it is said above them', async () => {
    const finishing = later()
    answer(`POST ${CALLBACK}`, finishing.reply)
    await start(list(OFF))
    leave()
    await open(ADDRESS)
    expect(byTest('services-signing-in').text()).toBe('Signing in…')
    expect(has('service-signing-in')).toBe(false)
    finishing.give(error(424, 'SERVICE_FAILED', 'Jira said: No.'))
    await settle()
    expect(has('services-signing-in')).toBe(false)
    expect(byTest('services-error').text()).toBe('Jira said: No.')
  })

  it('reloading sends nothing again', async () => {
    await start(list(OFF))
    leave()
    await open('/services/callback')
    expect(isAtServices()).toEqual(['/', 'settings', 'services'])
    expect(callbacks()).toEqual([])
    expect(has('service-signing-in')).toBe(false)
  })

  it('disconnecting', async () => {
    const SIGN_IN = '/api/services/jira/sign-in'
    await show(list(connected()))
    answer(`DELETE ${SIGN_IN}`, error(500, 'INTERNAL', 'The Hub could not save it.'))
    await press('service-button')
    expect(byTest('service-error').text()).toBe('The Hub could not save it.')
    expect(cardButton().text()).toBe('Disconnect')

    answer(`DELETE ${SIGN_IN}`, 'pending')
    await after(40_000, async () => {
      await cardButton().trigger('click')
      await vi.advanceTimersByTimeAsync(39_000)
      expect(isDisabled()).toBe(true)
    })
    expect(byTest('service-error').text()).toBe(CANT_REACH)
    expect(cardButton().text()).toBe('Disconnect')
    expect(isDisabled()).toBe(false)
    expect(has('unreachable')).toBe(false)

    answer(`DELETE ${SIGN_IN}`, { status: 204 })
    await press('service-button')
    expect(reads()).toBe(1)
    answer('GET /api/services', list(OFF))
    await send('services.changed')
    expect(card().text()).toBe('JiraRead and change Jira issuesConnect')
  })

  it('signing out forgets what was under way', async () => {
    const opened = vi.spyOn(browser, 'open').mockImplementation(() => {})
    const connecting = later()
    await show(list(OFF))
    answer(`POST ${CONNECT}`, connecting.reply)
    await press('service-button')
    session.signedIn = false
    await settle()
    connecting.give(ok({ url: PAGE }))
    await settle()
    expect(opened).not.toHaveBeenCalled()
  })
})
