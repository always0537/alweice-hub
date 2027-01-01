import { describe, expect, it } from 'vitest'
import type { MachineView, UpdateResult } from '../src/api'
import { openEdit } from '../src/files/edit/edits'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { openMachines as openMachinesAt, ui } from '../src/ui'
import { fakeFile, typeAtEnd } from './edit-helpers'
import { answer, calls, error, lastSocket, open, openSection, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
  id,
  name: `box-${id}`,
  target: `wc@${id}.lan`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
  ...over,
})
const ok = (body: unknown) => ({ status: 200, body })

let seq = 0
async function send(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}

async function openMachines(
  machines: MachineView[] = [],
  configHosts: string[] = [],
  updates: Record<string, unknown> = {},
) {
  seq = 0
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', ok({ machines, configHosts, ...updates }))
  for (const m of machines) {
    answer(`GET /api/machines/${m.id}/api/sessions`, ok({ sessions: [], seq: 0, run: `R-${m.id}` }))
    answer(`GET /api/machines/${m.id}/api/agents`, ok({ agents: [] }))
  }
  await open('/')
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map((m) => [m.id, `R-${m.id}`])) },
  })
  await settle()
  await openSection('machines')
}

const dialog = () => wrapper.find('[role=dialog]')
const title = () => document.getElementById(dialog().attributes('aria-labelledby')!)?.textContent
const rows = () => wrapper.findAll('[data-test=machine]')
const row = (id: string) => wrapper.get(`[data-test=machine][data-id="${id}"]`)
const textsOf = (selector: string) => wrapper.findAll(selector).map((n) => n.text())

describe('machines dialog (PRD-33)', () => {
  it('opens in Settings (V1)', async () => {
    await openMachines()
    expect([ui.dialog, ui.section]).toEqual(['settings', 'machines'])
    expect(title()).toBe('Settings')
    expect(wrapper.get('[data-test=settings-heading]').text()).toBe(texts.machines)
    expect(texts.machines).toBe('Machines')
    expect(wrapper.findAll('[role=dialog]')).toHaveLength(1)
  })

  it('says when there are no other machines (V2)', async () => {
    await openMachines()
    expect(wrapper.get('[data-test=machines-empty]').text()).toBe('No other machines added yet.')
    expect(rows()).toHaveLength(0)
    expect(wrapper.get('[data-test=machine-add]').text()).toBe('Add machine')
  })

  it('lists the machines in order, with state, reason and warnings (V3)', async () => {
    await openMachines([
      machine('a', { name: 'gpu-box', target: 'wc@gpu' }),
      machine('b', {
        name: 'build',
        target: 'dev-box',
        state: 'offline',
        reason: 'auth_failed',
        actions: ['reconnect', 'password'],
        warnings: [{ kind: 'linger', user: 'wc' }],
      }),
    ])
    expect(wrapper.find('[data-test=machines-empty]').exists()).toBe(false)
    expect(textsOf('[data-test=machine-name]')).toEqual(['gpu-box', 'build'])
    expect(textsOf('[data-test=machine-target]')).toEqual(['wc@gpu', 'dev-box'])
    expect(textsOf('[data-test=machine-state]')).toEqual(['Connected', 'Offline'])
    expect(textsOf('[data-test=machine-os]')).toEqual(['Linux', 'Linux'])
    expect(row('a').find('[data-test=machine-reason]').exists()).toBe(false)
    expect(row('b').get('[data-test=machine-reason]').text()).toBe('Sign-in failed')
    expect(row('a').find('[data-test=machine-warning]').exists()).toBe(false)
    expect(row('b').get('[data-test=machine-warning]').text()).toBe(
      "If this computer disconnects, the machine's Alweice Hub and conversations stop. To keep them running, run: sudo loginctl enable-linger wc",
    )

    await send('machine.state', {
      id: 'a',
      state: 'offline',
      reason: 'unreachable',
      actions: ['reconnect'],
      warnings: [{ kind: 'session_bound' }],
      compatible: true,
      remoteVersion: '0.8.0',
      remoteApi: 1,
    })
    expect(row('a').get('[data-test=machine-state]').text()).toBe('Offline')
    expect(row('a').get('[data-test=machine-reason]').text()).toBe("Can't reach it")
    expect(row('a').get('[data-test=machine-warning]').text()).toBe(
      "If this computer disconnects, the machine's Alweice Hub and conversations stop: it runs inside this computer's SSH session.",
    )
    await send('machine.state', {
      id: 'b',
      state: 'connecting',
      reason: null,
      actions: [],
      warnings: [],
      compatible: true,
      remoteVersion: '0.8.0',
      remoteApi: 1,
    })
    expect(row('b').get('[data-test=machine-state]').text()).toBe('Connecting…')
    expect(row('b').find('[data-test=machine-reason]').exists()).toBe(false)
  })
})

describe('machines dialog texts (PRD-33)', () => {
  it('say what PRD-33 says', () => {
    expect(texts.machineState).toEqual({
      connected: 'Connected',
      connecting: 'Connecting…',
      offline: 'Offline',
    })
    expect(texts.machineReason).toEqual({
      unreachable: "Can't reach it",
      timeout: "It didn't answer in time",
      auth_failed: 'Sign-in failed',
      host_key_changed: 'Host key changed',
      host_key_unknown: "The jump host's key isn't trusted",
      hub_missing: 'Alweice Hub is missing',
      start_failed: "Alweice Hub didn't start",
      ssh_missing: 'No ssh on this computer',
      disconnected: 'Disconnected',
      unofficial: "Alweice Hub on it isn't an official release",
    })
  })
})

const callsTo = (prefix: string) =>
  calls
    .filter((c) => c.path.startsWith(prefix) && c.method !== 'GET')
    .map((c) => `${c.method} ${c.path}${c.body === undefined ? '' : ' ' + c.body}`)
const offline = (reason: string, actions: string[]): Partial<MachineView> => ({
  state: 'offline',
  reason,
  actions: ['reconnect', ...actions],
})
const stateEvent = (id: string, over: Partial<MachineView>) => ({
  id,
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
  ...over,
})

describe('managing a machine (PRD-33)', () => {
  it('renames it in place; Escape cancels; the core says why a name is refused (V4)', async () => {
    await openMachines([machine('a', { name: 'old' })])
    const field = () => wrapper.get('[data-test=machine-rename-input]')

    await wrapper.get('[data-test=machine-name]').trigger('click')
    await field().setValue('nope')
    await field().trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('[data-test=machine-rename-input]').exists()).toBe(false)
    expect(callsTo('/api/machines/a')).toEqual([])

    answer('PATCH /api/machines/a', error(400, 'INVALID_NAME', 'A name is 1 to 40 characters.'))
    await wrapper.get('[data-test=machine-name]').trigger('click')
    await field().setValue('   ')
    await field().trigger('submit')
    await settle()
    expect(wrapper.get('[data-test=machine-rename-error]').text()).toBe(
      'A name is 1 to 40 characters.',
    )

    answer('PATCH /api/machines/a', ok(machine('a', { name: 'gpu' })))
    await field().setValue('gpu')
    await field().trigger('keydown', { key: 'Enter' })
    await field().trigger('submit')
    await settle()
    expect(callsTo('/api/machines/a')).toEqual([
      'PATCH /api/machines/a {"name":"   "}',
      'PATCH /api/machines/a {"name":"gpu"}',
    ])
    expect(wrapper.find('[data-test=machine-rename-input]').exists()).toBe(false)
    expect(wrapper.get('[data-test=machine-name]').text()).toBe('gpu')
  })

  it('removes it after a question that says its Hub stays (V5)', async () => {
    await openMachines([machine('a', { name: 'gpu' }), machine('b')])
    await row('a').get('[data-test=machine-remove]').trigger('click')
    expect(row('a').get('[data-test=machine-remove-text]').text()).toBe(
      'Remove "gpu"? Alweice Hub on it keeps running and is not uninstalled.',
    )
    await row('a').get('[data-test=machine-cancel-remove]').trigger('click')
    expect(row('a').find('[data-test=machine-remove-text]').exists()).toBe(false)
    expect(callsTo('/api/machines/a')).toEqual([])

    answer('DELETE /api/machines/a', { status: 204 })
    await row('a').get('[data-test=machine-remove]').trigger('click')
    await row('a').get('[data-test=machine-confirm-remove]').trigger('click')
    await settle()
    expect(callsTo('/api/machines/a')).toEqual(['DELETE /api/machines/a'])
    await send('machine.removed', { id: 'a', name: 'gpu' })
    expect(rows().map((r) => r.attributes('data-id'))).toEqual(['b'])
  })

  it('warns of the unsaved text on it, however many files (PRD-40)', async () => {
    const files = ['/w/1.txt', '/w/2.txt'].map((path) => {
      const file = fakeFile(path, 'ab', {}, 'a')
      file.failSaves('DISK_FULL')
      return { path, file }
    })
    await openMachines([machine('a', { features: ['files', 'files-edit'] }), machine('b')])
    const warning = (id: string) => row(id).find('[data-test=machine-remove-unsaved]')
    const ask = (id: string) => row(id).get('[data-test=machine-remove]').trigger('click')
    await ask('a')
    expect(warning('a').exists()).toBe(false)
    for (const [i, { path }] of files.entries()) {
      const doc = openEdit('a', path)
      await settle()
      typeAtEnd(doc, 'c')
      expect(await doc.flush()).toBe(false)
      await settle()
      expect(warning('a').text()).toBe(
        [
          'Unsaved text in 1 file on this machine will be deleted.',
          'Unsaved text in 2 files on this machine will be deleted.',
        ][i],
      )
    }
    await ask('b')
    expect(row('b').find('[data-test=machine-remove-text]').exists()).toBe(true)
    expect(warning('b').exists()).toBe(false)
  })

  it('reconnects, not while connecting (V6)', async () => {
    await openMachines([machine('a', offline('unreachable', []))])
    answer('POST /api/machines/a/connect', { status: 202, body: {} })
    const btn = () => row('a').get('[data-test=machine-reconnect]')
    expect(btn().text()).toBe('Reconnect')
    await btn().trigger('click')
    await settle()
    expect(callsTo('/api/machines/a')).toEqual(['POST /api/machines/a/connect {}'])
    await send('machine.state', stateEvent('a', { state: 'connecting' }))
    expect(btn().attributes('disabled')).toBeDefined()
    await send('machine.state', stateEvent('a', { state: 'connected' }))
    expect(btn().attributes('disabled')).toBeUndefined()
  })

  it('connects to a program that is no official release only after a warning (PRD-59)', async () => {
    const held = { ...offline('unofficial', ['trust_build']), heldBuild: 'ab12' }
    await openMachines([machine('a', held)])
    expect(row('a').get('[data-test=machine-reason]').text()).toBe(
      "Alweice Hub on it isn't an official release",
    )
    const get = (name: string) => row('a').get(`[data-test=machine-trust${name}]`)
    await get('').trigger('click')
    expect(get('-warning').text()).toContain('someone may have replaced it')
    await get('-cancel').trigger('click')
    expect(row('a').find('[data-test=machine-trust-panel]').exists()).toBe(false)
    expect(callsTo('/api/machines/a')).toEqual([])

    answer('POST /api/machines/a/trust-build', error(409, 'BUILD_CHANGED', 'It changed.'))
    await get('').trigger('click')
    await get('-accept').trigger('click')
    await settle()
    expect(get('-error').text()).toBe('It changed.')
    answer('POST /api/machines/a/trust-build', { status: 202, body: {} })
    await get('-accept').trigger('click')
    await settle()
    expect(callsTo('/api/machines/a')).toEqual([
      'POST /api/machines/a/trust-build {"build":"ab12"}',
      'POST /api/machines/a/trust-build {"build":"ab12"}',
    ])
    expect(row('a').find('[data-test=machine-trust-panel]').exists()).toBe(false)

    await send(
      'machine.state',
      stateEvent('a', { state: 'connected', warnings: [{ kind: 'unofficial' }, { kind: 'newer' as 'linger' }] }),
    )
    const warnings = row('a').findAll('[data-test=machine-warning]')
    expect(warnings.map((w) => w.text())).toEqual([
      "Alweice Hub on this machine isn't an official release. You chose to connect anyway.",
    ])
  })

  it('takes the password again after a failed sign-in (V7)', async () => {
    await openMachines([machine('a', offline('auth_failed', ['password']))])
    answer('POST /api/machines/a/connect', { status: 202, body: {} })
    await row('a').get('[data-test=machine-password]').trigger('click')
    expect(row('a').get('[data-test=machine-password]').text()).toBe('Enter password again')
    const field = row('a').get('[data-test=machine-password-input]')
    expect(field.attributes('type')).toBe('password')
    expect(field.attributes('autocomplete')).toBe('off')
    expect(document.activeElement).toBe(field.element)
    await field.setValue('hunter2')
    await row('a').get('[data-test=machine-password-form]').trigger('submit')
    await settle()
    expect(callsTo('/api/machines/a')).toEqual([
      'POST /api/machines/a/connect {"password":"hunter2"}',
    ])
    expect(row('a').find('[data-test=machine-password-input]').exists()).toBe(false)

    await send('machine.state', stateEvent('a', { state: 'connecting' }))
    await send('machine.state', stateEvent('a', offline('auth_failed', ['password'])))
    expect(row('a').get('[data-test=machine-reason]').text()).toBe('Sign-in failed')
    await row('a').get('[data-test=machine-password]').trigger('click')
    expect(
      (row('a').get('[data-test=machine-password-input]').element as HTMLInputElement).value,
    ).toBe('')
  })

  it('redeploys, showing the step until done (V8)', async () => {
    await openMachines([machine('a', offline('hub_missing', ['redeploy']))])
    answer('POST /api/machines/a/redeploy', { status: 202, body: { job: 'J1' } })
    await row('a').get('[data-test=machine-redeploy]').trigger('click')
    await settle()
    expect(callsTo('/api/machines/a')).toEqual(['POST /api/machines/a/redeploy {}'])
    await send('machine.add', { job: 'J1', step: 'install', status: 'running' })
    expect(row('a').get('[data-test=machine-progress] [aria-current=step]').text()).toBe(
      'Install Alweice Hub',
    )
    await send('machine.add', { job: 'J1', status: 'done', machine: 'a' })
    await send('machine.state', stateEvent('a', { state: 'connected' }))
    expect(row('a').find('[data-test=machine-progress]').exists()).toBe(false)
    expect(row('a').get('[data-test=machine-state]').text()).toBe('Connected')
  })

  it('checks a changed host key and accepts it when asked (V9)', async () => {
    await openMachines([machine('a', offline('host_key_changed', ['accept_host_key']))])
    const probe = { probe: 'P1', fingerprint: 'SHA256:abc', keyType: 'ssh-ed25519' }
    answer('POST /api/machines/a/host-key/probe', ok(probe))
    const check = () => row('a').get('[data-test=machine-check-host-key]')
    expect(check().text()).toBe('Check the new host key')

    await check().trigger('click')
    await settle()
    expect(row('a').get('[data-test=machine-host-key-warning]').text()).toBe(
      texts.hostKeyChangedWarning,
    )
    expect(row('a').get('[data-test=machine-host-key-fingerprint]').text()).toBe(
      'ssh-ed25519 SHA256:abc',
    )
    await row('a').get('[data-test=machine-host-key-cancel]').trigger('click')
    expect(row('a').find('[data-test=machine-host-key]').exists()).toBe(false)

    await check().trigger('click')
    await settle()
    answer(
      'POST /api/machines/a/host-key',
      error(404, 'PROBE_EXPIRED', 'That host key check expired. Check again.'),
      { status: 200, body: {} },
    )
    await row('a').get('[data-test=machine-host-key-accept]').trigger('click')
    await settle()
    expect(row('a').get('[data-test=machine-host-key-error]').text()).toBe(
      'That host key check expired. Check again.',
    )
    await check().trigger('click')
    await settle()
    await row('a').get('[data-test=machine-host-key-accept]').trigger('click')
    await settle()
    expect(row('a').find('[data-test=machine-host-key]').exists()).toBe(false)
    expect(callsTo('/api/machines/a')).toEqual([
      'POST /api/machines/a/host-key/probe {}',
      'POST /api/machines/a/host-key/probe {}',
      'POST /api/machines/a/host-key {"probe":"P1"}',
      'POST /api/machines/a/host-key/probe {}',
      'POST /api/machines/a/host-key {"probe":"P1"}',
    ])
  })
})

const PROBE = {
  probe: 'P1',
  resolved: { host: 'dev.lan', port: 22, user: 'wc' },
  keyType: 'ssh-ed25519',
  fingerprint: 'SHA256:abcdef',
  keyWorks: true,
  suggestedName: 'dev-box',
}
const addCalls = () =>
  calls
    .filter((c) => c.method === 'POST' && c.path.startsWith('/api/machines') && !c.path.includes('/a/'))
    .map((c) => `${c.method} ${c.path} ${c.body}`)

async function startAdding(configHosts: string[] = ['dev-box', 'gpu']) {
  await openMachines([], configHosts)
  await wrapper.get('[data-test=machine-add]').trigger('click')
  await settle()
}

async function next(target: string) {
  await wrapper.get('[data-test=add-machine-target]').setValue(target)
  await wrapper.get('[data-test=add-machine-target]').trigger('submit')
  await settle()
}

describe('adding a machine (PRD-33)', () => {
  it('checks the target, offering the config hosts; failures keep the step (V10)', async () => {
    await startAdding()
    const target = wrapper.get('[data-test=add-machine-target]')
    const list = wrapper.get('[data-test=add-machine-hosts]')
    expect(target.attributes('list')).toBe(list.attributes('id'))
    expect(list.findAll('option').map((o) => o.attributes('value'))).toEqual(['dev-box', 'gpu'])
    expect(wrapper.text()).toContain('SSH host')
    expect(wrapper.text()).toContain('A Host from your SSH config, or user@host[:port]')
    expect(wrapper.get('[data-test=add-machine-next]').text()).toBe('Next')

    const failures = [
      error(400, 'INVALID_TARGET', 'That is not an SSH target.'),
      error(424, 'UNREACHABLE', "Couldn't reach dev.lan:22."),
      error(424, 'TIMEOUT', "dev.lan:22 didn't answer in time."),
      error(409, 'SSH_MISSING', 'There is no ssh on this computer.'),
    ]
    for (const f of failures) {
      answer('POST /api/machines/probe', f)
      await next('dev-box')
      expect(wrapper.get('[data-test=add-machine-error]').text()).toBe(f.body.error.message)
      expect(wrapper.find('[data-test=add-machine-target]').exists()).toBe(true)
      expect(session.phase).toBe('ready')
    }
    expect(addCalls()).toEqual(Array(4).fill('POST /api/machines/probe {"target":"dev-box"}'))
  })

  it('shows the host key and the name; adds only once confirmed (V11)', async () => {
    await startAdding()
    answer('POST /api/machines/probe', ok(PROBE))
    await next('dev-box')
    expect(wrapper.text()).toContain("Check that this is your machine's host key:")
    expect(wrapper.get('[data-test=add-machine-who]').text()).toBe('wc@dev.lan:22')
    expect(wrapper.get('[data-test=add-machine-fingerprint]').text()).toBe(
      'ssh-ed25519 SHA256:abcdef',
    )
    const name = () => wrapper.get('[data-test=add-machine-name]').element as HTMLInputElement
    expect(name().value).toBe('dev-box')

    await wrapper.get('[data-test=add-machine-reject]').trigger('click')
    expect(wrapper.find('[data-test=add-machine-target]').exists()).toBe(true)
    expect(addCalls()).toEqual(['POST /api/machines/probe {"target":"dev-box"}'])

    await next('dev-box')
    await wrapper.get('[data-test=add-machine-name]').setValue('dev')
    answer('POST /api/machines', { status: 202, body: { job: 'J1' } })
    expect(wrapper.get('[data-test=add-machine-confirm]').text()).toBe('Add')
    await wrapper.get('[data-test=add-machine-confirm]').trigger('submit')
    await settle()
    expect(addCalls().at(-1)).toBe('POST /api/machines {"probe":"P1","name":"dev"}')
  })
})

const steps = () =>
  wrapper
    .findAll('[data-test=machine-step]')
    .map((s) => `${s.text()}: ${s.attributes('data-state')}`)

async function startJob(job = 'J1') {
  await startAdding()
  answer('POST /api/machines/probe', ok(PROBE))
  await next('dev-box')
  answer('POST /api/machines', { status: 202, body: { job } })
  await wrapper.get('[data-test=add-machine-confirm]').trigger('submit')
  await settle()
}
const progress = (job: string, step: string) =>
  send('machine.add', { job, step, status: 'running' })
const jobCalls = () =>
  calls.filter((c) => c.path.startsWith('/api/machines/jobs/')).map((c) => `${c.method} ${c.path}`)

describe('a machine being added (PRD-33)', () => {
  it('shows the four steps as the job goes (V12)', async () => {
    await startJob()
    expect(steps()).toEqual([
      'Connect: current',
      'Check the system: pending',
      'Install Alweice Hub: pending',
      'Connect to Alweice Hub: pending',
    ])
    await progress('J1', 'connect')
    await progress('J1', 'system')
    expect(steps()).toEqual([
      'Connect: done',
      'Check the system: current',
      'Install Alweice Hub: pending',
      'Connect to Alweice Hub: pending',
    ])
    expect(wrapper.get('[aria-current=step]').text()).toBe('Check the system')
    await progress('J1', 'install')
    expect(steps()[2]).toBe('Install Alweice Hub: current')
    await progress('J1', 'hub')
    expect(steps()).toEqual([
      'Connect: done',
      'Check the system: done',
      'Install Alweice Hub: done',
      'Connect to Alweice Hub: current',
    ])
    await progress('J1', 'connect_hub')
    expect(steps()[3]).toBe('Connect to Alweice Hub: current')
  })

  it('a step skipped (no install) shows as done (V12)', async () => {
    await startJob()
    await progress('J1', 'system')
    await progress('J1', 'connect_hub')
    expect(steps()).toEqual([
      'Connect: done',
      'Check the system: done',
      'Install Alweice Hub: done',
      'Connect to Alweice Hub: current',
    ])
  })

  it('asks for the password once, then goes on with a new job (V13)', async () => {
    await startJob()
    await progress('J1', 'connect')
    await send('machine.add', { job: 'J1', status: 'needs_password' })
    expect(wrapper.find('[data-test=machine-steps]').exists()).toBe(false)
    const field = wrapper.get('[data-test=add-machine-password]')
    expect(field.attributes('type')).toBe('password')
    expect(field.attributes('autocomplete')).toBe('off')
    expect(document.activeElement).toBe(field.element)
    expect(wrapper.text()).toContain('Password for wc@dev.lan')
    expect(wrapper.text()).toContain("Used once to put this Hub's key on the machine. It isn't saved.")

    answer('POST /api/machines', { status: 202, body: { job: 'J2' } })
    await field.setValue('hunter2')
    await wrapper.get('[data-test=add-machine-password-form]').trigger('submit')
    await settle()
    expect(addCalls().at(-1)).toBe(
      'POST /api/machines {"probe":"P1","name":"dev-box","password":"hunter2"}',
    )
    await progress('J2', 'install')
    expect(steps()[2]).toBe('Install Alweice Hub: current')
    await wrapper.get('[aria-label=Close]').trigger('click')
    await settle()
    expect(jobCalls()).toEqual(['DELETE /api/machines/jobs/J2'])
  })

  it('done: back at the list with the new machine on it (V14)', async () => {
    await startJob()
    await progress('J1', 'hub')
    answer('GET /api/machines', ok({ machines: [machine('c', { name: 'dev-box' })], configHosts: [] }))
    answer('GET /api/machines/c/api/sessions', ok({ sessions: [], seq: 0, run: 'R-c' }))
    answer('GET /api/machines/c/api/agents', ok({ agents: [] }))
    await send('machine.added', { id: 'c', name: 'dev-box' })
    await send('machine.add', { job: 'J1', status: 'done', machine: 'c' })
    expect(wrapper.find('[data-test=add-machine]').exists()).toBe(false)
    expect(textsOf('[data-test=machine-name]')).toEqual(['dev-box'])
    await wrapper.get('[aria-label=Close]').trigger('click')
    await settle()
    expect(jobCalls()).toEqual([])
  })

  it('failed: the reason, the log, and a way back to try again (V15)', async () => {
    await startJob()
    await progress('J1', 'install')
    await send('machine.add', {
      job: 'J1',
      status: 'failed',
      error: { code: 'INSTALL_FAILED', message: "Couldn't install Alweice Hub.", log: 'line 1\nline 2' },
    })
    expect(wrapper.get('[data-test=add-machine-failure]').text()).toBe(
      "Couldn't install Alweice Hub.",
    )
    const log = wrapper.get('[data-test=add-machine-log]')
    expect(log.get('summary').text()).toBe('Show log')
    expect(log.get('pre').text()).toBe('line 1\nline 2')
    expect(log.get('pre').classes()).toContain('font-mono')
    expect(log.get('pre').classes()).toContain('overflow-auto')

    expect(wrapper.get('[data-test=add-machine-retry]').text()).toBe('Try again')
    await wrapper.get('[data-test=add-machine-retry]').trigger('click')
    expect((wrapper.get('[data-test=add-machine-target]').element as HTMLInputElement).value).toBe(
      'dev-box',
    )
    answer('POST /api/machines/probe', ok(PROBE))
    await next('dev-box')
    await wrapper.get('[data-test=add-machine-name]').setValue('mine')
    answer('POST /api/machines', { status: 202, body: { job: 'J2' } })
    await wrapper.get('[data-test=add-machine-confirm]').trigger('submit')
    await settle()
    await send('machine.add', {
      job: 'J2',
      status: 'failed',
      error: { code: 'DUPLICATE', message: 'dev.lan is already added as "dev".' },
    })
    expect(wrapper.get('[data-test=add-machine-failure]').text()).toBe(
      'dev.lan is already added as "dev".',
    )
    expect(wrapper.find('[data-test=add-machine-log]').exists()).toBe(false)
    await wrapper.get('[data-test=add-machine-retry]').trigger('click')
    answer('POST /api/machines/probe', ok(PROBE))
    await next('dev-box')
    expect((wrapper.get('[data-test=add-machine-name]').element as HTMLInputElement).value).toBe(
      'mine',
    )
    expect(jobCalls()).toEqual([])
  })

  it('Cancel stops the job, which then says it was cancelled (V16)', async () => {
    await startJob()
    await progress('J1', 'system')
    answer('DELETE /api/machines/jobs/J1', { status: 204 })
    expect(wrapper.get('[data-test=add-machine-cancel]').text()).toBe('Cancel')
    await wrapper.get('[data-test=add-machine-cancel]').trigger('click')
    await settle()
    expect(jobCalls()).toEqual(['DELETE /api/machines/jobs/J1'])
    await send('machine.add', {
      job: 'J1',
      status: 'failed',
      error: { code: 'CANCELLED', message: 'Cancelled.' },
    })
    expect(wrapper.get('[data-test=add-machine-failure]').text()).toBe('Cancelled.')
    await wrapper.get('[aria-label=Close]').trigger('click')
    await settle()
    expect(jobCalls()).toEqual(['DELETE /api/machines/jobs/J1'])
  })

  it('closing the dialog while the job runs cancels it (V16)', async () => {
    for (const close of ['button', 'escape'] as const) {
      calls.length = 0
      await startJob()
      await progress('J1', 'connect')
      answer('DELETE /api/machines/jobs/J1', { status: 204 })
      if (close === 'button') await wrapper.get('[aria-label=Close]').trigger('click')
      else wrapper.get('dialog').element.dispatchEvent(new Event('cancel', { cancelable: true }))
      await settle()
      expect(ui.dialog).toBe('none')
      expect(jobCalls()).toEqual(['DELETE /api/machines/jobs/J1'])
      wrapper.unmount()
    }
  })

  it('closing before the first event still cancels; after failing, nothing (V16)', async () => {
    await startJob()
    answer('DELETE /api/machines/jobs/J1', { status: 204 })
    await wrapper.get('[aria-label=Close]').trigger('click')
    await settle()
    expect(jobCalls()).toEqual(['DELETE /api/machines/jobs/J1'])
    wrapper.unmount()

    calls.length = 0
    await startJob('J3')
    await send('machine.add', {
      job: 'J3',
      status: 'failed',
      error: { code: 'UNREACHABLE', message: "Couldn't reach dev.lan:22." },
    })
    await wrapper.get('[aria-label=Close]').trigger('click')
    await settle()
    expect(jobCalls()).toEqual([])
  })
})

describe('openMachines (PRD-33)', () => {
  async function signedIn(reason: string, action: string) {
    await openMachines([machine('b'), machine('a', offline(reason, [action]))])
    await wrapper.get('[aria-label=Close]').trigger('click')
    await settle()
    expect(ui.dialog).toBe('none')
  }

  it('at a machine: the password field, focused (V17)', async () => {
    await signedIn('auth_failed', 'password')
    openMachinesAt({ machine: 'a', action: 'password' })
    await settle()
    expect([ui.dialog, ui.section]).toEqual(['settings', 'machines'])
    const field = row('a').get('[data-test=machine-password-input]')
    expect(document.activeElement).toBe(field.element)
    expect(row('b').find('[data-test=machine-password-input]').exists()).toBe(false)
  })

  it('at a machine: redeploying, started at once (V17)', async () => {
    await signedIn('hub_missing', 'redeploy')
    answer('POST /api/machines/a/redeploy', { status: 202, body: { job: 'J1' } })
    openMachinesAt({ machine: 'a', action: 'redeploy' })
    await settle()
    expect(callsTo('/api/machines/a')).toEqual(['POST /api/machines/a/redeploy {}'])
    expect(row('a').find('[data-test=machine-steps]').exists()).toBe(true)
  })

  it('at a machine: its new host key, being read (V17)', async () => {
    await signedIn('host_key_changed', 'accept_host_key')
    answer('POST /api/machines/a/host-key/probe', ok({ probe: 'P', fingerprint: 'SHA256:z', keyType: 'ssh-rsa' }))
    openMachinesAt({ machine: 'a', action: 'accept_host_key' })
    await settle()
    expect(callsTo('/api/machines/a')).toEqual(['POST /api/machines/a/host-key/probe {}'])
    expect(row('a').get('[data-test=machine-host-key-fingerprint]').text()).toBe('ssh-rsa SHA256:z')
  })

  it('at adding one (V17)', async () => {
    await signedIn('unreachable', 'reconnect')
    openMachinesAt({ action: 'add' })
    await settle()
    expect(wrapper.find('[data-test=add-machine-target]').exists()).toBe(true)
    expect(wrapper.find('[data-test=machine]').exists()).toBe(false)

    answer('POST /api/machines/a/redeploy', { status: 202, body: { job: 'J1' } })
    openMachinesAt({ machine: 'a' })
    await settle()
    expect(wrapper.find('[data-test=add-machine]').exists()).toBe(false)
    expect(rows()).toHaveLength(2)
  })
})

type Info = { update?: UpdateResult | null; hasUpdate?: boolean; newerThanLocal?: boolean }
const listed = (id: string, over: Partial<MachineView> = {}, info: Info = {}) =>
  ({ ...machine(id, over), update: null, hasUpdate: false, newerThanLocal: false, ...info }) as MachineView
const updateFields = (over: Record<string, unknown> = {}, local: Record<string, unknown> = {}) => ({
  latest: '0.9.0',
  local: { version: '0.8.0', api: 1, update: null, hasUpdate: false, ...local },
  batch: null,
  ...over,
})
const localRow = () => wrapper.get('[data-test=machine-local-row]')
const has = (r: { find(s: string): { exists(): boolean } }, test: string) =>
  r.find(`[data-test=${test}]`).exists()
const failed = (message: string): UpdateResult => ({
  status: 'failed',
  step: 'download',
  message,
  log: null,
  kept: null,
  rollbackFailed: false,
})

describe('machines dialog: versions and updates (PRD35-S5)', () => {
  it('lists this computer first, and each version with what is newer (V4)', async () => {
    await openMachines(
      [
        listed('a', {}, { hasUpdate: true }),
        listed('b', { state: 'offline', reason: 'unreachable', remoteVersion: '0.7.0' }),
        listed('c', { remoteVersion: '0.9.0' }),
      ],
      [],
      updateFields({}, { hasUpdate: true }),
    )
    const items = wrapper.findAll('ul > li')
    expect(items[0]!.attributes('data-test')).toBe('machine-local-row')
    expect(rows()).toHaveLength(3)
    expect(localRow().get('[data-test=machine-local-name]').text()).toBe('This computer')
    expect(localRow().get('[data-test=machine-local-version]').text()).toBe('0.8.0')
    expect(localRow().get('[data-test=machine-local-new-version]').text()).toBe('New version 0.9.0')
    expect(localRow().get('[data-test=machine-local-update]').text()).toBe('Update')
    expect(localRow().findAll('button').map((b) => b.text())).toEqual(['Update'])

    expect(row('a').get('[data-test=machine-version]').text()).toBe('0.8.0')
    expect(row('a').get('[data-test=machine-new-version]').text()).toBe('New version 0.9.0')
    expect(row('a').get('[data-test=machine-update]').text()).toBe('Update')
    expect(row('b').get('[data-test=machine-version]').text()).toBe('—')
    for (const id of ['b', 'c']) {
      expect(has(row(id), 'machine-new-version'), id).toBe(false)
      expect(has(row(id), 'machine-update'), id).toBe(false)
      expect(has(row(id), 'machine-update-local'), id).toBe(false)
    }
    expect(row('c').get('[data-test=machine-version]').text()).toBe('0.9.0')
  })

  it('without a latest version known, nothing has a newer one (V5)', async () => {
    await openMachines([listed('a'), listed('b')], [], updateFields({ latest: null }))
    expect(has(localRow(), 'machine-local-new-version')).toBe(false)
    expect(has(localRow(), 'machine-local-update')).toBe(false)
    for (const id of ['a', 'b']) {
      expect(has(row(id), 'machine-new-version')).toBe(false)
      expect(has(row(id), 'machine-update')).toBe(false)
    }
  })

  it('a machine newer than this computer offers to update this one (V6)', async () => {
    await openMachines(
      [listed('a', { remoteVersion: '0.9.0' }, { newerThanLocal: true }), listed('b')],
      [],
      updateFields(),
    )
    expect(row('a').get('[data-test=machine-remote-newer]').text()).toBe('Newer than this computer')
    expect(row('a').get('[data-test=machine-update-local]').text()).toBe('Update this computer')
    expect(has(row('b'), 'machine-remote-newer')).toBe(false)
    expect(has(row('b'), 'machine-update-local')).toBe(false)
  })

  it('a machine whose API differs gets the update that brings them together (V7)', async () => {
    await openMachines(
      [
        listed('a', { compatible: false, remoteApi: 0, remoteVersion: '0.3.0' }),
        listed('b', { compatible: false, remoteApi: 2, remoteVersion: '1.0.0' }),
      ],
      [],
      updateFields({ latest: null }),
    )
    expect(has(row('a'), 'machine-update')).toBe(true)
    expect(has(row('a'), 'machine-update-local')).toBe(false)
    expect(has(row('b'), 'machine-update')).toBe(false)
    expect(row('b').get('[data-test=machine-update-local]').text()).toBe('Update this computer')
  })

  it('a machine updating says so and holds what the core refuses meanwhile (V8)', async () => {
    await openMachines(
      [
        listed(
          'a',
          { actions: ['reconnect', 'redeploy'] },
          { hasUpdate: true, update: { status: 'running' } },
        ),
      ],
      [],
      updateFields(),
    )
    expect(row('a').get('[data-test=machine-update-result]').text()).toBe('Updating…')
    expect(has(row('a'), 'machine-update')).toBe(false)
    for (const test of ['machine-reconnect', 'machine-remove', 'machine-redeploy']) {
      const btn = row('a').get(`[data-test=${test}]`)
      expect(btn.attributes('disabled'), test).toBeDefined()
      expect(btn.attributes('data-tip'), test).toBe('Updating…')
    }
    await row('a').get('[data-test=machine-name]').trigger('click')
    expect(row('a').find('[data-test=machine-rename-input]').exists()).toBe(true)

    await send('machine.update', { id: 'a', status: 'done', from: '0.8.0', to: '0.9.0' })
    expect(row('a').get('[data-test=machine-remove]').attributes('disabled')).toBeUndefined()
  })

  it.each<[string, UpdateResult]>([
    ['prepares', { status: 'running', phase: 'preparing' }],
    ['waits', { status: 'waiting', to: '0.9.0', for: null, sessions: [] }],
  ])('a machine that %s for its update holds nothing but its own Update', async (_name, update) => {
    await openMachines(
      [
        listed('a', { actions: ['reconnect'] }, { hasUpdate: true, update }),
        listed('b', {}, { hasUpdate: true }),
        listed('c', { remoteVersion: '1.0.0' }, { newerThanLocal: true }),
      ],
      [],
      updateFields({}, { hasUpdate: true }),
    )
    const isFree = (r: ReturnType<typeof row>, test: string) =>
      r.get(`[data-test=${test}]`).attributes('disabled') === undefined
    expect(has(row('a'), 'machine-update')).toBe(false)
    expect(isFree(row('a'), 'machine-reconnect')).toBe(true)
    expect(isFree(row('a'), 'machine-remove')).toBe(true)
    expect(isFree(row('b'), 'machine-update')).toBe(true)
    expect(isFree(localRow() as never, 'machine-local-update')).toBe(true)

    await send('machine.update', { id: 'local', ...update })
    expect(has(localRow(), 'machine-local-update')).toBe(false)
    expect(has(row('c'), 'machine-update-local')).toBe(false)
    expect(row('c').get('[data-test=machine-remote-newer]').text()).toBe('Newer than this computer')
    expect(isFree(row('b'), 'machine-update')).toBe(true)
  })

  it('a canceled update says so, for each', async () => {
    const update = { status: 'canceled' } as const
    await openMachines([listed('a', {}, { update })], [], updateFields({}, { update }))
    expect(row('a').get('[data-test=machine-update-result]').text()).toBe('Update canceled')
    expect(localRow().get('[data-test=machine-local-result]').text()).toBe('Update canceled')
  })

  it('each row says how its last update went (V9)', async () => {
    await openMachines(
      [
        listed('a', {}, { update: { status: 'done', from: '0.8.0', to: '0.9.0' } }),
        listed('b', {}, { update: { status: 'up_to_date', version: '0.9.0' } }),
        listed('c', {}, { update: failed('Update failed at download: boom\nLog: /tmp/u.log') }),
        listed(
          'd',
          { compatible: false, remoteApi: 0 },
          { update: { status: 'up_to_date', version: '0.9.0' } },
        ),
      ],
      [],
      updateFields({}, { update: failed('no network') }),
    )
    const result = (id: string) => row(id).get('[data-test=machine-update-result]')
    expect(result('a').text()).toBe('Updated to 0.9.0')
    expect(result('b').text()).toBe('Already up to date')
    const spans = result('c').findAll('span')
    expect(spans[0]!.text()).toBe('Update failed')
    expect(spans[1]!.element.textContent).toBe('Update failed at download: boom\nLog: /tmp/u.log')
    expect(spans[1]!.classes()).toContain('whitespace-pre-line')
    expect(result('d').text()).toBe(
      "Already on the latest release, but its version still doesn't match this one.",
    )
    const local = localRow().get('[data-test=machine-local-result]')
    expect(local.text()).toContain("Couldn't update this computer")
    expect(local.text()).toContain('no network')
  })

  it('this computer waits while another machine updates (V10)', async () => {
    await openMachines(
      [
        listed('a', {}, { hasUpdate: true, update: { status: 'running' } }),
        listed('b', { remoteVersion: '0.9.0' }, { newerThanLocal: true }),
      ],
      [],
      updateFields({}, { hasUpdate: true }),
    )
    const wait = 'Wait until the machines that are updating finish.'
    expect(localRow().get('[data-test=machine-local-update]').attributes('disabled')).toBeDefined()
    expect(localRow().get('[data-test=machine-local-update-wait]').text()).toBe(wait)
    expect(row('b').get('[data-test=machine-update-local]').attributes('disabled')).toBeDefined()
    expect(row('b').get('[data-test=machine-update-wait]').text()).toBe(wait)
  })

  it('the other machines wait while this computer updates (V10b)', async () => {
    await openMachines(
      [
        listed('b', {}, { hasUpdate: true }),
        listed('c', { compatible: false, remoteApi: 0 }),
      ],
      [],
      updateFields({}, { hasUpdate: true, update: { status: 'running' } }),
    )
    const wait = 'Wait until this computer finishes updating.'
    for (const id of ['b', 'c']) {
      expect(row(id).get('[data-test=machine-update]').attributes('disabled'), id).toBeDefined()
      expect(row(id).get('[data-test=machine-update-wait]').text(), id).toBe(wait)
    }
    expect(localRow().get('[data-test=machine-local-result]').text()).toBe('Updating…')
    expect(wrapper.get('[data-test=machine-update-all]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-test=machine-update-all-wait]').text()).toBe(wait)
  })
})

describe('the connection script of a machine (PRD-83)', () => {
  const VPN = 'sh /home/me/vpn.sh'
  const kept = (script: string | null, error: string | null = null) => ok({ script, error })
  const button = (id: string) => row(id).get('[data-test=machine-script]')
  const field = () => wrapper.get<HTMLInputElement>('[data-test=machine-script-input]')
  const save = () => wrapper.get<HTMLButtonElement>('[data-test=machine-script-save]')
  const form = () => wrapper.find('[data-test=machine-script-form]')
  const saved = () =>
    calls.filter((c) => c.method === 'PUT').map((c) => [c.path, JSON.parse(c.body ?? '')])

  async function openScript(id: string) {
    await button(id).trigger('click')
    await settle()
  }

  async function submit(text: string) {
    await field().setValue(text)
    await form().trigger('submit')
    await settle()
  }

  it('is set, changed and cleared', async () => {
    await openMachines([machine('a')])
    answer('GET /api/machines/a/script', kept(null), kept(VPN))
    answer('PUT /api/machines/a/script', kept(VPN), kept(null))
    await openScript('a')
    expect(field().element.value).toBe('')
    expect(field().attributes()).toMatchObject({
      spellcheck: 'false',
      autocapitalize: 'off',
      autocomplete: 'off',
    })
    expect(wrapper.get('[data-test=machine-script-help]').text()).toBe(texts.connectionScriptHelp)
    await submit(VPN)
    expect(form().exists()).toBe(false)

    await openScript('a')
    expect(field().element.value).toBe(VPN)
    await submit('')
    expect(form().exists()).toBe(false)
    expect(saved()).toEqual([
      ['/api/machines/a/script', { script: VPN }],
      ['/api/machines/a/script', { script: '' }],
    ])
  })

  it('shows an example for the system of this computer', async () => {
    await openMachines([machine('a')])
    answer('GET /api/machines/a/script', kept(null))
    await openScript('a')
    machinesState.localOs = 'windows'
    await settle()
    expect(field().attributes('placeholder')).toBe(
      'powershell -NoProfile -ExecutionPolicy Bypass -File "C:\\scripts\\vpn.ps1"',
    )
    machinesState.localOs = 'linux'
    await settle()
    expect(field().attributes('placeholder')).toBe('sh /home/me/vpn.sh')
  })

  it('cannot be saved before it is read', async () => {
    await openMachines([machine('a')])
    answer('GET /api/machines/a/script', 'pending')
    await openScript('a')
    expect([field().element.disabled, save().element.disabled]).toEqual([true, true])
    await form().trigger('submit')
    await settle()
    expect(saved()).toEqual([])
  })

  it('says why it is not saved and keeps the text', async () => {
    await openMachines([machine('a'), machine('b')])
    answer('GET /api/machines/a/script', kept(null))
    answer('GET /api/machines/b/script', kept(VPN))
    answer(
      'PUT /api/machines/a/script',
      error(400, 'INVALID_SCRIPT', 'A quotation mark is not closed.'),
    )
    await openScript('a')
    await submit('sh "vpn')
    expect(wrapper.get('[data-test=machine-script-error]').text()).toBe(
      'A quotation mark is not closed.',
    )
    expect([field().element.value, save().element.disabled]).toEqual(['sh "vpn', false])

    await openScript('b')
    expect(wrapper.findAll('[data-test=machine-script-form]')).toHaveLength(1)
    expect(field().element.value).toBe(VPN)
    expect(wrapper.find('[data-test=machine-script-error]').exists()).toBe(false)
    await wrapper.get('[data-test=machine-script-cancel]').trigger('click')
    expect(form().exists()).toBe(false)
  })

  it('says that it runs, and why it failed', async () => {
    await openMachines([machine('a', { state: 'connecting', script: 'set' })])
    const stateText = () => row('a').get('[data-test=machine-state]').text()
    const failed = () => row('a').find('[data-test=machine-script-failed]')
    expect(stateText()).toBe('Connecting…')
    await send('machine.script', { id: 'a', script: 'running' })
    expect(stateText()).toBe('Running its connection script…')
    expect(failed().exists()).toBe(false)

    answer(
      'GET /api/machines/a/script',
      kept(VPN, 'no menu'),
      error(404, 'MACHINE_NOT_FOUND', 'That machine is gone.'),
    )
    await send('machine.script', { id: 'a', script: 'failed' })
    expect(stateText()).toBe('Connecting…')
    expect(failed().text()).toBe('Its connection script failed: no menu')

    await send('machine.script', { id: 'a', script: 'running' })
    await send('machine.script', { id: 'a', script: 'failed' })
    expect(failed().text()).toBe('Its connection script failed.')
    await send('machine.script', { id: 'a', script: null })
    expect(failed().exists()).toBe(false)
  })

  it('reads why it failed when the page opens', async () => {
    answer('GET /api/machines/a/script', kept(VPN, 'no menu'))
    await openMachines([machine('a', { state: 'offline', script: 'failed' }), machine('b')])
    expect(row('a').get('[data-test=machine-script-failed]').text()).toBe(
      'Its connection script failed: no menu',
    )
    expect(calls.filter((c) => c.path.endsWith('/script'))).toHaveLength(1)
  })
})
