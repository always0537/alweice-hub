// The machines dialog (PRD-33): the sidebar's Machines button, the list of the other machines and
// what the `machine.*` events change in it.
import { describe, expect, it } from 'vitest'
import type { MachineView } from '../src/api'
import { texts } from '../src/texts'
import { ui } from '../src/ui'
import { answer, lastSocket, open, settle, state, useFakeCore, wrapper } from './harness'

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
/** A `machine.*` event from the core. */
async function send(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}

/** Signed in on `/` with `machines`, the events connected, the machines dialog open. */
async function openMachines(machines: MachineView[] = [], configHosts: string[] = []) {
  seq = 0
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/machines', ok({ machines, configHosts }))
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
  await wrapper.get('[data-test=machines]').trigger('click')
  await settle()
}

const dialog = () => wrapper.find('[role=dialog]')
const title = () => document.getElementById(dialog().attributes('aria-labelledby')!)?.textContent
const rows = () => wrapper.findAll('[data-test=machine]')
const row = (id: string) => wrapper.get(`[data-test=machine][data-id="${id}"]`)
const textsOf = (selector: string) => wrapper.findAll(selector).map((n) => n.text())

describe('machines dialog (PRD-33)', () => {
  it('the sidebar button opens it in place of another dialog (V1)', async () => {
    await openMachines()
    expect(ui.dialog).toBe('machines')
    expect(title()).toBe(texts.machines)
    expect(texts.machines).toBe('Machines')
    const btn = wrapper.get('[data-test=machines]')
    expect(btn.attributes('aria-label')).toBe('Machines')
    expect(btn.attributes('data-tip')).toBe('Machines')

    // Devices replaces it, and the Machines button replaces Devices again.
    await wrapper.get('[data-test=devices]').trigger('click')
    expect(ui.dialog).toBe('devices')
    await wrapper.get('[data-test=machines]').trigger('click')
    await settle()
    expect(ui.dialog).toBe('machines')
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

    // The state follows the events.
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
    })
  })
})
