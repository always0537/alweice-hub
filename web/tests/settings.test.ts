import { describe, expect, it, vi } from 'vitest'
import { API_VERSION, type Agent, type Device, type MachineView } from '../src/api'
import { lockNow, markUnlocked } from '../src/lock'
import { session } from '../src/session'
import { closeDialog, openAgentSettings, openMachines, openPlugins, openSettings, ui } from '../src/ui'
import {
  answer,
  calls,
  DEVICE,
  error,
  KINDS,
  lastSocket,
  open,
  router,
  settle,
  signIn,
  state,
  useFakeCore,
  wrapper,
} from './harness'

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
  remoteVersion: '0.14.0',
  remoteApi: 1,
  features: ['files', 'plugins', 'plugin-settings', 'service-accounts'],
  ...over,
})
const offline = (id: string, over: Partial<MachineView> = {}) =>
  machine(id, { state: 'offline', reason: 'unreachable', ...over })
const agent = (name: string, over: Partial<Agent> = {}): Agent => ({
  id: 'A1',
  name,
  kind: 'k',
  kindName: 'Kind',
  isDefaultDir: true,
  dirPath: '/h/.k',
  status: 'not_signed_in',
  hint: null,
  ...over,
})
const THIS: Device = {
  id: 'D1',
  name: 'Chrome on Windows',
  thisDevice: true,
  state: 'in_use',
  lastUsedAt: null,
  passkey: false,
}
const NO_PLUGINS = {
  git: true,
  agents: [],
  marketplaces: [],
  plugins: [],
  jobs: [],
  checks: [],
}

let seq = 0
async function send(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}
async function hello(...machines: MachineView[]) {
  seq = 0
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map((m) => [m.id, `R-${m.id}`])) },
  })
  await settle()
}

async function start(...machines: MachineView[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', ok({ machines, configHosts: [] }))
  answer('GET /api/devices', ok({ devices: [THIS] }))
  answer('GET /api/agents', ok({ agents: [agent('here')] }))
  for (const at of ['', ...machines.map((m) => `/api/machines/${m.id}`)]) {
    answer(`GET ${at}/api/plugins/hub`, ok(NO_PLUGINS))
    answer(`GET ${at}/api/plugins/jobs`, ok({ jobs: [], checks: [] }))
  }
  for (const { id } of machines) {
    const at = `/api/machines/${id}/api`
    answer(`GET ${at}/sessions`, ok({ sessions: [], seq: 0, run: `R-${id}` }))
    answer(`GET ${at}/quotas`, ok({ seq: 0, quotas: [] }))
    answer(`GET ${at}/agents`, ok({ agents: [agent(`on ${id}`)] }))
    answer(`GET ${at}/agent-kinds`, ok(KINDS))
    answer(`GET ${at}/agents/scan`, ok({ clis: [], candidates: [] }))
  }
  await open('/')
  await hello(...machines)
  calls.length = 0
}
async function openAt(show: () => void) {
  show()
  await settle()
}
const byTest = (test: string) => wrapper.find(`[data-test=${test}]`)
const has = (test: string) => byTest(test).exists()
const press = async (test: string) => {
  await wrapper.get(`[data-test=${test}]`).trigger('click')
  await settle()
}
const go = (section: string) => press(`settings-nav-${section}`)
const close = async () => {
  await wrapper.get('[aria-label=Close]').trigger('click')
  await settle()
}
const at = () => [byTest('settings-heading').text(), ui.machine]
const agentNames = () => wrapper.findAll('[data-test=agent] [data-test=name]').map((n) => n.text())
const sent = (method: string, path: string) =>
  calls.filter((c) => c.method === method && c.path === path)
const scans = () => calls.map((c) => c.path).filter((p) => p.endsWith('/agents/scan'))
const PICKER = 
  '#agents-machine, #system-prompt-machine, #plugins-machine, #variables-machine'
async function pick(name: string) {
  const picker = wrapper.get(PICKER)
  await picker.trigger('click')
  await settle()
  await wrapper
    .findAll('[role=dialog] [role=option]')
    .find((o) => o.text().includes(name))!
    .trigger('mousedown')
  await settle()
}
const picked = () => wrapper.get(PICKER).text()
async function lockAndUnlock(...machines: MachineView[]) {
  lockNow()
  await settle()
  expect(wrapper.find('[role=dialog]').exists()).toBe(false)
  markUnlocked()
  await settle()
  await hello(...machines)
}

describe('the parts', () => {
  it('are listed in order, and shown in the same dialog', async () => {
    await start()
    await press('settings')
    const el = wrapper.get('dialog').element
    const nav = wrapper.get('nav[aria-label=Settings]')
    expect(nav.findAll('button').map((b) => b.text())).toEqual([
      'This device',
      'Agents',
      'System prompt',
      'Plugins',
      'Services',
      'Variables',
      'Machines',
      'Devices',
    ])
    const current = () => nav.findAll('[aria-current=page]').map((b) => b.text())
    const shown = {
      thisDevice: ['This device', 'this-device-theme'],
      agents: ['Agents', 'add-form'],
      systemPrompt: ['System prompt', 'system-prompt'],
      plugins: ['Plugins', 'plugin-manager'],
      services: ['Services', 'services'],
      variables: ['Variables', 'variable-manager'],
      machines: ['Machines', 'machine-local-row'],
      devices: ['Devices', 'device'],
    } as const
    expect(current()).toEqual(['This device'])
    for (const [section, [label, content]] of Object.entries(shown)) {
      await go(section)
      expect(current()).toEqual([label])
      expect(byTest('settings-heading').text()).toBe(label)
      const visible = Object.values(shown)
        .map(([, test]) => test)
        .filter((test) => has(test) && byTest(test).isVisible())
      expect(visible).toEqual([content])
      expect(document.activeElement).toBe(byTest(`settings-nav-${section}`).element)
      expect(wrapper.get('dialog').element).toBe(el)
    }
  })

  it('each part has its name as a tip', async () => {
    await start()
    await openAt(() => openSettings())
    const buttons = wrapper.findAll('nav[aria-label=Settings] button')
    expect(buttons).toHaveLength(8)
    for (const b of buttons) expect(b.attributes('title')).toBe(b.text())
  })

  it('the current part is scrolled into view', async () => {
    await start()
    const scrolled: unknown[] = []
    vi.spyOn(Element.prototype, 'scrollIntoView').mockImplementation(function (this: Element, to) {
      scrolled.push([(this as HTMLElement).dataset.test, to])
    })
    const nearest = { block: 'nearest', inline: 'nearest' }
    await openAt(() => openMachines())
    expect(scrolled).toEqual([['settings-nav-machines', nearest]])
    await go('agents')
    expect(scrolled.slice(1)).toEqual([['settings-nav-agents', nearest]])
  })

  it('start at their top', async () => {
    await start()
    await openAt(() => openSettings('devices'))
    const content = byTest('settings-content').element
    content.scrollTop = 50
    await go('agents')
    expect(content.scrollTop).toBe(0)
  })
})

describe('This device', () => {
  it('sets the theme at once', async () => {
    await start()
    await openAt(() => openSettings())
    const chosen = () =>
      wrapper.findAll('[data-test=this-device-theme] button').map((b) => [
        b.text(),
        b.attributes('aria-pressed'),
      ])
    const isKept = () => [
      document.documentElement.dataset.theme,
      localStorage.getItem('alweice-hub-theme'),
    ]
    await press('theme-light')
    expect(chosen()).toEqual([
      ['Dark', 'false'],
      ['Light', 'true'],
    ])
    expect(isKept()).toEqual(['light', 'light'])
    await press('theme-monokai')
    expect(chosen()).toEqual([
      ['Dark', 'true'],
      ['Light', 'false'],
    ])
    expect(isKept()).toEqual(['monokai', 'monokai'])
  })

  it('links to the licenses of the Hub and of the web app', async () => {
    await start()
    await openAt(() => openSettings())
    const links = byTest('licenses').findAll('a')
    expect(links.map((a) => [a.text(), a.attributes('href')])).toEqual([
      ['Alweice Hub', '/api/licenses'],
      ['Web app', '/THIRD-PARTY-LICENSES.txt'],
    ])
  })

  it('without the device list: only what needs it waits, or can be tried again', async () => {
    await start()
    answer('GET /api/devices', 'pending')
    await openAt(() => openSettings())
    expect(wrapper.findAll('[data-test=this-device-loading]')).toHaveLength(2)
    expect(byTest('sign-out').attributes('disabled')).toBeUndefined()
    closeDialog()
    await settle()

    answer('GET /api/devices', error(500, 'INTERNAL', 'No.'))
    await openAt(() => openSettings())
    for (const row of ['this-device-notifications', 'this-device-fingerprint']) {
      expect(byTest(row).text()).toContain("Couldn't load devices. Try again.")
      expect(byTest(row).get('[data-test=this-device-retry]').text()).toBe('Retry')
    }
    await press('theme-light')
    expect(document.documentElement.dataset.theme).toBe('light')
    await press('theme-monokai')
    answer('GET /api/devices', ok({ devices: [THIS] }))
    await press('this-device-retry')
    expect(has('this-device-retry')).toBe(false)
    expect(has('device-notifications-area')).toBe(true)
    expect(has('device-set-up')).toBe(true)

    answer('GET /api/devices', error(500, 'INTERNAL', 'No.'))
    await go('devices')
    await go('thisDevice')
    answer('POST /api/auth/logout', { status: 204 })
    await press('sign-out')
    expect(session.signedIn).toBe(false)
  })
})

describe('signed out with Settings open', () => {
  const ways: [string, () => Promise<void>][] = [
    [
      'Sign out',
      async () => {
        answer('POST /api/auth/logout', { status: 204 })
        await press('sign-out')
      },
    ],
    [
      'a 401',
      async () => {
        answer('GET /api/devices', error(401, 'UNAUTHORIZED', 'Sign in first.'))
        await go('devices')
      },
    ],
    [
      'the lock screen',
      async () => {
        answer('POST /api/auth/logout', { status: 204 })
        lockNow()
        await settle()
        expect(ui.dialog).toBe('settings')
        await wrapper
          .findAll('button')
          .find((b) => b.text() === 'Sign out')!
          .trigger('click')
        await settle()
      },
    ],
    [
      'removing this device',
      async () => {
        answer('DELETE /api/devices/D1', { status: 204 })
        await go('devices')
        await press('device-remove')
        await press('device-confirm-remove')
      },
    ],
  ]
  it.each(ways)('%s: it is not open after signing in again', async (_, signOut) => {
    await start()
    await press('settings')
    await signOut()
    expect(session.signedIn).toBe(false)
    expect(router.currentRoute.value.path).toBe('/login')
    expect(ui.dialog).toBe('none')

    const noPasskey = { device: { ...DEVICE, passkeyAvailable: 'use_localhost' as const } }
    answer('GET /api/auth/state', state(true, true, API_VERSION, noPasskey))
    answer('POST /api/auth/login', { status: 204 })
    await signIn('the password')
    expect(router.currentRoute.value.path).toBe('/')
    expect(wrapper.find('[role=dialog]').exists()).toBe(false)
  })

  it('is there again when the core could not be reached', async () => {
    await start()
    await press('settings')
    answer('POST /api/auth/logout', 'network-error')
    await press('sign-out')
    expect(has('unreachable')).toBe(true)
    expect(ui.dialog).toBe('settings')
    await wrapper.get('[data-test=unreachable] button').trigger('click')
    await settle()
    expect(has('settings-heading')).toBe(true)
  })
})

describe('where it opens', () => {
  it('at the part and the machine asked for', async () => {
    await start(machine('a'))
    await openAt(() => openAgentSettings('a'))
    expect(at()).toEqual(['Agents', 'a'])
    expect(agentNames()).toEqual(['on a'])
    await openAt(() => openPlugins('a'))
    expect(at()).toEqual(['Plugins', 'a'])
    expect(sent('GET', '/api/machines/a/api/plugins/hub')).toHaveLength(1)
    await openAt(() => openMachines({ machine: 'a' }))
    expect(at()).toEqual(['Machines', 'local'])
    await openAt(() => openSettings('devices'))
    expect(at()).toEqual(['Devices', 'local'])
    expect(wrapper.findAll('[role=dialog]')).toHaveLength(1)

    closeDialog()
    expect([ui.dialog, ui.section, ui.machine]).toEqual(['none', 'thisDevice', 'local'])
  })

  it('a fix is started once', async () => {
    const REDEPLOY = '/api/machines/a/redeploy'
    const a = offline('a', { reason: 'hub_missing', actions: ['redeploy'] })
    await start(a)
    answer(`POST ${REDEPLOY}`, { status: 202, body: { job: 'J1' } })
    await openAt(() => openMachines({ machine: 'a', action: 'redeploy' }))
    expect(sent('POST', REDEPLOY)).toHaveLength(1)
    await go('devices')
    await go('machines')
    await lockAndUnlock(a)
    expect(at()).toEqual(['Machines', 'local'])
    await go('agents')
    await lockAndUnlock(a)
    expect(at()).toEqual(['Agents', 'local'])
    await go('machines')
    expect(byTest('machine').isVisible()).toBe(true)
    expect(sent('POST', REDEPLOY)).toHaveLength(1)
  })
})

describe('machines', () => {
  it('has the core look for a new release each time it is shown', async () => {
    const checks = () => sent('POST', '/api/update/check').length
    await start()
    await press('settings')
    expect(checks()).toBe(0)
    await go('machines')
    expect(checks()).toBe(1)
    await go('agents')
    expect(checks()).toBe(1)
    await go('machines')
    expect(checks()).toBe(2)
    await close()
    expect(checks()).toBe(2)

    await openAt(() => openMachines())
    expect(checks()).toBe(3)
  })

  it('adding one goes on while another part is shown, until the dialog is closed', async () => {
    const JOB = '/api/machines/jobs/J1'
    await start()
    answer(
      'POST /api/machines/probe',
      ok({
        probe: 'P1',
        resolved: { host: 'dev.lan', port: 22, user: 'wc' },
        keyType: 'ssh-ed25519',
        fingerprint: 'SHA256:abcdef',
        keyWorks: true,
        suggestedName: 'dev',
      }),
    )
    answer('POST /api/machines', { status: 202, body: { job: 'J1' } })
    answer(`DELETE ${JOB}`, { status: 204 })
    await openAt(() => openMachines({ action: 'add' }))
    await wrapper.get('[data-test=add-machine-target]').setValue('dev')
    await wrapper.get('[data-test=add-machine-target]').trigger('submit')
    await settle()
    await wrapper.get('[data-test=add-machine-confirm]').trigger('submit')
    await settle()
    await send('machine.add', { job: 'J1', step: 'system', status: 'running' })

    await go('agents')
    expect(byTest('settings-machines').isVisible()).toBe(false)
    await send('machine.add', { job: 'J1', step: 'install', status: 'running' })
    await go('machines')
    expect(byTest('settings-machines').isVisible()).toBe(true)
    expect(byTest('add-machine-progress').get('[aria-current=step]').text()).toBe(
      'Install Alweice Hub',
    )
    expect(sent('DELETE', JOB)).toEqual([])
    await go('agents')
    await close()
    expect(sent('DELETE', JOB)).toHaveLength(1)
  })
})

describe('the machine of Agents, System prompt, Plugins and Variables', () => {
  it('is the same one in all', async () => {
    await start(machine('a'))
    await openAt(() => openAgentSettings())
    expect(agentNames()).toEqual(['here'])
    calls.length = 0
    await pick('box-a')
    expect(agentNames()).toEqual(['on a'])
    await go('systemPrompt')
    expect(picked()).toBe('box-a')
    expect(sent('GET', '/api/machines/a/api/agents/prompts')).toHaveLength(1)
    await go('plugins')
    expect(picked()).toBe('box-a')
    expect(sent('GET', '/api/machines/a/api/plugins/hub')).toHaveLength(1)
    await go('variables')
    expect(picked()).toBe('box-a')
    expect(sent('GET', '/api/machines/a/api/variables')).toHaveLength(1)
    await go('agents')
    expect(picked()).toBe('box-a')
    expect(agentNames()).toEqual(['on a'])
    const paths = calls.map((c) => c.path).filter((p) => /\/api\/(agent|plugins|variables)/.test(p))
    expect(paths.filter((p) => !p.startsWith('/api/machines/a/api/'))).toEqual([])
  })

  it('is this computer again once removed, also while Machines is shown', async () => {
    await start(machine('a'))
    await openAt(() => openAgentSettings('a'))
    await go('machines')
    await send('machine.removed', { id: 'a', name: 'box-a' })
    await go('agents')
    expect(at()).toEqual(['Agents', 'local'])
    expect(agentNames()).toEqual(['here'])
    expect(has('agents-machine')).toBe(false)
    await go('plugins')
    expect(has('plugins-machine')).toBe(false)
  })
})

describe('auto compact', () => {
  const PATH = '/api/auto-compact'
  const OF_A = `/api/machines/a${PATH}`
  const value = () => wrapper.get('#auto-compact-default').text()
  async function choose(label: string) {
    await wrapper.get('#auto-compact-default').trigger('click')
    const options = wrapper.findAll('#auto-compact-default-list [role=option]')
    await options.find((o) => o.text() === label)!.trigger('mousedown')
    await settle()
  }

  it('is read and changed on the machine picked', async () => {
    await start(machine('a'))
    answer(`GET ${OF_A}`, ok({ threshold: 50 }))
    answer(`PUT ${OF_A}`, ok({ threshold: 0 }))
    await openAt(() => openAgentSettings())
    expect(value()).toBe('80%')
    await pick('box-a')
    expect(value()).toBe('50%')
    await choose('Off')
    expect(value()).toBe('Off')
    expect(sent('PUT', OF_A).map((c) => JSON.parse(c.body!))).toEqual([{ threshold: 0 }])
    expect(sent('PUT', PATH)).toEqual([])
  })

  it('goes back and says why when it is not saved', async () => {
    await start()
    answer(`PUT ${PATH}`, error(400, 'BAD_REQUEST', 'Not now.'))
    await openAt(() => openAgentSettings())
    await choose('20%')
    expect(value()).toBe('80%')
    expect(byTest('auto-compact-save-error').text()).toBe('Not now.')
  })

  it('says that an older Hub has to be updated', async () => {
    await start()
    answer(`GET ${PATH}`, error(404, 'NOT_FOUND', 'Not found.'))
    await openAt(() => openAgentSettings())
    expect(byTest('auto-compact-outdated').text()).toBe(
      'Update the Hub on this machine to use auto compact.',
    )
    expect(has('auto-compact-retry')).toBe(false)
  })

  it('says why it could not be read, and tries again', async () => {
    await start()
    answer(`GET ${PATH}`, error(409, 'X', 'Not now.'), ok({ threshold: 30 }))
    await openAt(() => openAgentSettings())
    expect(byTest('auto-compact-load-error').text()).toBe('Not now.')
    await press('auto-compact-retry')
    expect(value()).toBe('30%')
  })
})

describe('agents of a machine that cannot be used', () => {
  it.each<[string, Partial<MachineView>, string]>([
    ['offline', offline('a'), 'box-a is offline. Reconnect it in Machines.'],
    [
      'another API',
      { compatible: false, remoteVersion: '0.2.0' },
      "Version doesn't match: this Hub 0.8.0, the machine 0.2.0",
    ],
  ])('%s: says why, and asks once it can be', async (_, over, why) => {
    await start(machine('a', over))
    await openAt(() => openAgentSettings('a'))
    expect(byTest('agents-notice').text()).toBe(why)
    expect(has('add-form')).toBe(false)
    expect(calls.filter((c) => c.path.startsWith('/api/machines/a/'))).toEqual([])

    await send('machine.state', machine('a'))
    expect(has('agents-notice')).toBe(false)
    expect(agentNames()).toEqual(['on a'])
  })

  it('an older Hub that is compatible is no such machine', async () => {
    await start(machine('a', { features: undefined, remoteVersion: '0.5.0' }))
    await openAt(() => openAgentSettings('a'))
    expect(has('agents-notice')).toBe(false)
    expect(agentNames()).toEqual(['on a'])
  })

  it('until the machines are read, it is loading', async () => {
    await start(machine('a'))
    await openAt(() => openAgentSettings('a'))
    answer('GET /api/machines', 'pending')
    lockNow()
    await settle()
    markUnlocked()
    await settle()
    expect(byTest('agents-notice').text()).toBe('Loading…')
    expect(ui.machine).toBe('a')
  })

  it('lost for a while: what was typed is there again', async () => {
    await start(machine('a'), offline('b'))
    await openAt(() => openAgentSettings('a'))
    await wrapper.get('#add-name').setValue('half')
    await send('machine.state', offline('a'))
    expect(byTest('agents-notice').text()).toBe('box-a is offline. Reconnect it in Machines.')
    expect(byTest('add-form').isVisible()).toBe(false)
    await send('machine.state', machine('a'))
    expect(byTest('add-form').isVisible()).toBe(true)
    expect(wrapper.get<HTMLInputElement>('#add-name').element.value).toBe('half')
    expect(scans()).toHaveLength(1)

    await send('machine.state', offline('a'))
    await pick('box-b')
    await pick('box-a')
    expect(has('add-form')).toBe(false)
    expect(scans()).toHaveLength(1)
  })

  it('lost while a folder is picked: the picker stays, as all else is behind it', async () => {
    const dirs = ok({ path: '/h', parent: '/', dirs: [], roots: ['/'] })
    await start(machine('a'))
    answer('GET /api/machines/a/api/dirs?path=', dirs)
    await openAt(() => openAgentSettings('a'))
    await press('browse-config-folder')
    await send('machine.state', offline('a'))
    expect(byTest('add-form').isVisible()).toBe(false)
    expect(byTest('folder-pick').isVisible()).toBe(true)
    await press('folder-pick')
    await send('machine.state', machine('a'))
    expect(wrapper.get<HTMLInputElement>('#add-folder').element.value).toBe('/h')
  })
})

describe('the result of a sign-in to an agent', () => {
  const START = 'POST /api/agents/A1/sign-in'
  const result = () => byTest('sign-in-steps')

  async function failed() {
    await start(machine('a'))
    answer('GET /api/agents/sign-ins', ok({ run: 'R1', signIns: [] }))
    answer(START, error(500, 'INTERNAL', 'No.'))
    await openAt(() => openAgentSettings())
    await press('sign-in')
    expect(result().text()).toContain('Sign-in failed.')
  }

  it('is kept while locked', async () => {
    await failed()
    await lockAndUnlock(machine('a'))
    expect(result().text()).toContain('Sign-in failed.')
  })

  it('is forgotten once another part or machine was shown', async () => {
    await failed()
    await go('plugins')
    await go('agents')
    expect(agentNames()).toEqual(['here'])
    expect(result().exists()).toBe(false)

    await press('sign-in')
    expect(result().exists()).toBe(true)
    await pick('box-a')
    await pick('This computer')
    expect(agentNames()).toEqual(['here'])
    expect(result().exists()).toBe(false)
  })
})
