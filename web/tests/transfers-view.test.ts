// The transfers between machines in the files panel (PRD-39 S8): the Transfers button and its
// count, opening the list in place of the tree and going back, what stays and what goes while it
// is open.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { panelState } from '../src/files/panel'
import { resetTree } from '../src/files/tree'
import { hideNotice } from '../src/files/notice'
import { transferPlanning, type Transfer } from '../src/files/transfers'
import { transfersView } from '../src/files/transfersView'
import { trashView } from '../src/files/trashView'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, lastSocket, router, settle, useFakeCore, wrapper } from './harness'
import { byTest, dir, hello, LIST, openPanel, page, remote, signedIn } from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  hideNotice()
})
afterEach(() => {
  closeRightPanel()
})

const FEATURES = ['files', 'files-manage', 'files-transfer']

const transfer = (id: string, over: Partial<Transfer> = {}): Transfer => ({
  id,
  op: 'copy',
  from: 'm1',
  to: 'local',
  dest: '/in',
  name: 'data',
  count: 1,
  state: 'queued',
  wait: null,
  files: 1,
  doneFiles: 0,
  bytes: 10,
  doneBytes: 0,
  speed: null,
  eta: null,
  failed: 0,
  at: 1,
  ended: null,
  ...over,
})
const listed = (...list: Transfer[]) => ({ status: 200, body: { transfers: list } })

let seq = 0
async function changed(data: unknown) {
  lastSocket().serverSend({
    machine: 'local',
    seq: ++seq,
    type: 'transfers.changed',
    session: null,
    data,
  })
  await settle()
}
async function machineEvent(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}

/** Machine m1 (`linux-41`) holding S9 in `/r/x`; the panel on this machine's `/w/p`. */
async function panelWith(...list: Transfer[]) {
  remote({ name: 'linux-41', features: FEATURES })
  answer('GET /api/transfers', listed(...list))
  answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
  answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('y')], { parent: '/r' }))
  await openPanel()
  await hello()
}

const button = () => wrapper.get('[data-test=transfers-button]')
const tree = () => wrapper.get('[data-test=tree]')
const shown = (el: Element) => (el as HTMLElement).style.display !== 'none'
const rows = () => wrapper.findAll('[data-test=transfer-row]')

async function openList() {
  ;(button().element as HTMLElement).focus()
  await button().trigger('click')
  await settle()
}

async function back() {
  await wrapper.get('[aria-label="Back to files"]').trigger('click')
  await settle()
}

describe('the Transfers button (V1)', () => {
  it('counts the transfers not over yet, following the events', async () => {
    await panelWith()
    expect(button().text()).toBe('Transfers')
    await changed({ transfer: transfer('T1', { state: 'running' }) })
    await changed({ transfer: transfer('T2', { state: 'waiting' }) })
    await changed({ transfer: transfer('T3', { state: 'done' }) })
    expect(button().text()).toBe('Transfers 2')
    await changed({ transfer: transfer('T1', { state: 'done' }) })
    expect(button().text()).toBe('Transfers 1')
  })

  it('reads the count from the list', async () => {
    await panelWith(
      transfer('T1', { state: 'running' }),
      transfer('T2', { state: 'waiting' }),
      transfer('T3', { state: 'done' }),
    )
    expect(button().text()).toBe('Transfers 2')
  })

  it('is there and can be pressed on another machine, offline, and before the tree is read', async () => {
    await panelWith()
    await router.push('/m/m1/sessions/S9')
    await settle()
    expect(panelState.location?.machine).toBe('m1')
    expect(button().attributes()).not.toHaveProperty('disabled')

    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    expect(byTest('panel-offline').exists()).toBe(true)
    await openList()
    expect(transfersView.open).toBe(true)
    expect(byTest('transfers').exists()).toBe(true)
    await back()
  })

  it('opens the list before the panel has a place', async () => {
    signedIn()
    answer('GET /api/sessions', 'pending')
    await openPanel()
    expect(panelState.location).toBe(null)
    expect(button().text()).toBe('Transfers')
    await openList()
    expect(byTest('transfers').exists()).toBe(true)
  })
})

describe('opening the list and going back (V2)', () => {
  it('takes the tree’s place, which stays; Back returns the focus to the button', async () => {
    await panelWith(transfer('T1', { state: 'running' }), transfer('T2'))
    await openList()
    expect(button().attributes('aria-pressed')).toBe('true')
    expect(byTest('transfers-title').text()).toBe('Transfers')
    expect(byTest('tree').exists()).toBe(true)
    expect(shown(tree().element)).toBe(false)
    expect(document.activeElement).toBe(rows()[0]!.element)

    await back()
    expect(byTest('transfers').exists()).toBe(false)
    expect(shown(tree().element)).toBe(true)
    expect(button().attributes('aria-pressed')).toBe('false')
    expect(document.activeElement).toBe(button().element)
  })

  it('with no transfers, the focus goes to Back to files', async () => {
    await panelWith()
    await openList()
    expect(document.activeElement).toBe(wrapper.get('[aria-label="Back to files"]').element)
  })

  it('Recently deleted closes it, and it closes Recently deleted', async () => {
    answer('GET /api/files/trash', 'pending')
    await panelWith()
    await openList()
    await wrapper.get('[data-test=panel-places]').trigger('click')
    await settle()
    await wrapper.get('[data-test=place-trash]').trigger('click')
    await settle()
    expect(trashView.open).toBe(true)
    expect(transfersView.open).toBe(false)
    expect(byTest('transfers').exists()).toBe(false)
    expect(byTest('trash').exists()).toBe(true)

    await openList()
    expect(trashView.open).toBe(false)
    expect(byTest('trash').exists()).toBe(false)
    expect(byTest('transfers').exists()).toBe(true)
  })

  it('stays open when the panel follows another machine’s conversation', async () => {
    await panelWith()
    await openList()
    await router.push('/m/m1/sessions/S9')
    await settle()
    expect(panelState.location?.machine).toBe('m1')
    expect(byTest('transfers').exists()).toBe(true)
  })

  it('closes when the user moves the panel: Places, Go, up one level, a drive, the machine', async () => {
    answer('POST /api/files/stat', {
      status: 200,
      body: { items: [{ path: '/w/p', kind: 'dir', mtime: 1 }] },
    })
    answer(LIST('/w'), page('/w', [dir('p')], { parent: '/' }))
    answer(LIST('/'), {
      ...page('/', [dir('w')], { parent: null }),
      body: { ...page('/', [dir('w')], { parent: null }).body, roots: ['/', '/mnt'] },
    })
    answer(LIST('/mnt'), page('/mnt', [], { parent: null }))
    answer(LIST('~'), page('/home/u', [], { parent: '/home' }))
    answer(LIST('/home/u'), page('/home/u', [], { parent: '/home' }))
    answer(LIST('~', 0, 'm1'), page('/home/wc', [], { parent: '/home' }))
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    await panelWith()

    // Up one level.
    await openList()
    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    expect(panelState.location?.root).toBe('/w')
    expect(transfersView.open).toBe(false)

    // Go, with a folder typed.
    await openList()
    await wrapper.get('[data-test=panel-path]').setValue('/w/p')
    await wrapper.get('[data-test=panel-go]').trigger('click')
    await settle()
    expect(panelState.location?.root).toBe('/w/p')
    expect(transfersView.open).toBe(false)

    // A drive of a machine with more than one.
    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    expect(panelState.location?.root).toBe('/')
    await openList()
    await wrapper.get('[data-test=panel-drive]').trigger('click')
    await settle()
    expect(transfersView.open).toBe(false)

    // A place picked in Places.
    await openList()
    await wrapper.get('[data-test=panel-places]').trigger('click')
    await settle()
    await wrapper.get('[data-test=place-home]').trigger('click')
    await settle()
    expect(transfersView.open).toBe(false)

    // Another machine picked.
    await openList()
    await wrapper.get('#panel-machine').trigger('click')
    const option = wrapper
      .findAll('#panel-machine-list li[role=option]')
      .find((o) => o.text().includes('linux-41'))!
    await option.trigger('mousedown')
    await settle()
    expect(panelState.location?.machine).toBe('m1')
    expect(transfersView.open).toBe(false)
  })

  it('closes when a button at the top acts on the tree', async () => {
    await panelWith()
    await openList()
    const newFolder = wrapper.get('[data-test=panel-action][data-action=new-folder]')
    expect(newFolder.attributes()).not.toHaveProperty('disabled')
    await newFolder.trigger('click')
    await settle()
    expect(transfersView.open).toBe(false)
    expect(shown(tree().element)).toBe(true)
  })

  it('closes on signing out and on locking', async () => {
    await panelWith()
    await openList()
    lockState.locked = true
    await settle()
    expect(transfersView.open).toBe(false)
    lockState.locked = false
    await settle()

    await openList()
    session.signedIn = false
    await settle()
    expect(transfersView.open).toBe(false)
  })
})

describe('what the open list hides and keeps (V13)', () => {
  it('one Loading… only, before the panel has a place', async () => {
    signedIn()
    answer('GET /api/sessions', 'pending')
    answer('GET /api/transfers', 'pending')
    await openPanel()
    expect(byTest('tree-loading').exists()).toBe(true)
    await openList()
    expect(byTest('tree-loading').exists()).toBe(false)
    const panel = wrapper.get('[data-test=file-panel]')
    expect(panel.text().split('Loading…')).toHaveLength(2)
  })

  it('no root error or machine notice; the bottom of the panel stays', async () => {
    remote({ name: 'linux-41', features: FEATURES })
    answer(LIST('/w/p'), {
      status: 403,
      body: { error: { code: 'PERMISSION_DENIED', message: 'Permission denied.' } },
    })
    await openPanel()
    await hello()
    expect(byTest('panel-error').exists()).toBe(true)
    transferPlanning.value = true
    await settle()
    await openList()
    expect(byTest('panel-error').exists()).toBe(false)
    expect(byTest('transfer-planning').exists()).toBe(true)
    transferPlanning.value = false
    await back()
    expect(byTest('panel-error').exists()).toBe(true)

    await router.push('/m/m1/sessions/S9')
    await settle()
    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    expect(byTest('panel-offline').exists()).toBe(true)
    await openList()
    expect(byTest('panel-offline').exists()).toBe(false)
  })
})
