import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { addPane, paneWidth, setPaneWidth } from '../src/files/extraPanes'
import { panes } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { hideNotice } from '../src/files/notice'
import { transferPlanning, type Transfer, transfers, unfinishedCount } from '../src/files/transfers'
import { openTransfers, transfersView } from '../src/files/transfersView'
import { openTrash, trashOpen } from '../src/files/trashView'
import { ui } from '../src/ui'
import {
  closeRightPanel,
  resetRightPanel,
  rightPanel,
  rightPanelShown,
} from '../src/workspace/layout'
import { addRightView, showRight } from '../src/workspace/rightView'
import { texts } from '../src/texts'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  router,
  setScreenWidth,
  settle,
  useFakeCore,
  wrapper,
} from './harness'
import { byTest, dir, file, hello, iconName, LIST, listOf, openPanel, page, remote, signedIn } from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  hideNotice()
})
afterEach(() => {
  setWidth(1024)
  panes.extra = []
  closeRightPanel()
})

function setWidth(value: number) {
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })
  window.dispatchEvent(new Event('resize'))
}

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

async function panelWith(...list: Transfer[]) {
  remote({ name: 'linux-41', features: FEATURES })
  answer('GET /api/transfers', listed(...list))
  answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
  answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('y')], { parent: '/r' }))
  await openPanel()
  await hello()
}

const button = () => wrapper.get('[data-test=transfers-button]')
const buttonName = () => {
  expect(button().attributes('data-tip')).toBe(button().attributes('aria-label'))
  return button().attributes('aria-label')
}
const tree = () => wrapper.get('[data-test=tree]')
const shown = (el: Element) => (el as HTMLElement).style.display !== 'none'
const rows = () => wrapper.findAll('[data-test=transfer-row]')

async function openList() {
  ;(button().element as HTMLElement).focus()
  await button().trigger('click')
  await settle()
}

async function back() {
  await wrapper.get('[data-test=transfers-back]').trigger('click')
  await settle()
}

describe('the Transfers button (V1)', () => {
  it('counts the transfers not over yet, following the events', async () => {
    await panelWith()
    expect(buttonName()).toBe('Transfers')
    await changed({ transfer: transfer('T1', { state: 'running' }) })
    await changed({ transfer: transfer('T2', { state: 'waiting' }) })
    await changed({ transfer: transfer('T3', { state: 'done' }) })
    expect(buttonName()).toBe('Transfers 2')
    await changed({ transfer: transfer('T1', { state: 'done' }) })
    expect(buttonName()).toBe('Transfers 1')
  })

  it('shows the count on the icon: none at 0, 99+ from 100, the name with all of it', async () => {
    await panelWith()
    expect(button().text()).toBe('')
    expect(byTest('transfers-count').exists()).toBe(false)
    for (const [n, shown] of [
      [2, '2'],
      [99, '99'],
      [100, '99+'],
      [120, '99+'],
    ] as const) {
      for (let i = unfinishedCount().value; i < n; i++) {
        lastSocket().serverSend({
          machine: 'local',
          seq: ++seq,
          type: 'transfers.changed',
          session: null,
          data: { transfer: transfer(`N${i}`) },
        })
      }
      await settle()
      expect(byTest('transfers-count').text()).toBe(shown)
      expect(byTest('transfers-count').attributes('aria-hidden')).toBe('true')
      expect(buttonName()).toBe(`Transfers ${n}`)
    }
  })

  it('reads the count from the list', async () => {
    await panelWith(
      transfer('T1', { state: 'running' }),
      transfer('T2', { state: 'waiting' }),
      transfer('T3', { state: 'done' }),
    )
    expect(buttonName()).toBe('Transfers 2')
  })

  it('is there and can be pressed on another machine, offline, and before the tree is read', async () => {
    await panelWith()
    await router.push('/m/m1/sessions/S9')
    await settle()
    expect(panes.main.location?.machine).toBe('m1')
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
    expect(panes.main.location).toBe(null)
    expect(buttonName()).toBe('Transfers')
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
    expect(trashOpen('main')).toBe(true)
    expect(transfersView.open).toBe(false)
    expect(byTest('transfers').exists()).toBe(false)
    expect(byTest('trash').exists()).toBe(true)

    await openList()
    expect(trashOpen('main')).toBe(false)
    expect(byTest('trash').exists()).toBe(false)
    expect(byTest('transfers').exists()).toBe(true)
  })

  it('stays open when the panel follows another machine’s conversation', async () => {
    await panelWith()
    await openList()
    await router.push('/m/m1/sessions/S9')
    await settle()
    expect(panes.main.location?.machine).toBe('m1')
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

    await openList()
    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    expect(panes.main.location?.root).toBe('/w')
    expect(transfersView.open).toBe(false)

    await openList()
    await wrapper.get('[data-test=panel-path]').setValue('/w/p')
    await wrapper.get('[data-test=panel-path]').trigger('keydown', { key: 'Enter' })
    await settle()
    expect(panes.main.location?.root).toBe('/w/p')
    expect(transfersView.open).toBe(false)

    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    await wrapper.get('[data-test=panel-up]').trigger('click')
    await settle()
    expect(panes.main.location?.root).toBe('/')
    await openList()
    await wrapper.get('[data-test=panel-drive]').trigger('click')
    await settle()
    expect(transfersView.open).toBe(false)

    await openList()
    await wrapper.get('[data-test=panel-places]').trigger('click')
    await settle()
    await wrapper.get('[data-test=place-home]').trigger('click')
    await settle()
    expect(transfersView.open).toBe(false)

    await openList()
    await wrapper.get('[data-test=panel-machine] button').trigger('click')
    const option = wrapper
      .findAll('[data-test=panel-machine] li[role=option]')
      .find((o) => o.text().includes('linux-41'))!
    await option.trigger('mousedown')
    await settle()
    expect(panes.main.location?.machine).toBe('m1')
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

const MB = 1024 * 1024
const rowOf = (id: string) => wrapper.get(`[data-test=transfer-row][data-id="${id}"]`)
const lineOf = (id: string, what: string) => rowOf(id).get(`[data-test=transfer-${what}]`).text()
const ids = () => rows().map((r) => r.attributes('data-id'))
const posted = (path: string) => calls.filter((c) => c.method === 'POST' && c.path === path).length
const reads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/transfers').length

describe('the list’s states (V3)', () => {
  it('loading, then empty', async () => {
    const slow = later()
    remote({ name: 'linux-41', features: FEATURES })
    answer('GET /api/transfers', slow.reply)
    answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
    await openPanel()
    await hello()
    await openList()
    expect(byTest('transfers-loading').text()).toBe('Loading…')
    slow.give(listed())
    await settle()
    expect(byTest('transfers-loading').exists()).toBe(false)
    expect(byTest('transfers-empty').text()).toBe('No transfers.')
  })

  it('unreadable: says so, and Retry reads again', async () => {
    remote({ name: 'linux-41', features: FEATURES })
    answer('GET /api/transfers', error(500, 'INTERNAL', 'Broken.'), listed(transfer('T1')))
    answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
    await openPanel()
    await hello()
    await openList()
    expect(byTest('transfers-error').text()).toContain("Can't load transfers.")
    const before = reads()
    await wrapper.get('[data-test=transfers-retry]').trigger('click')
    await settle()
    expect(reads()).toBe(before + 1)
    expect(byTest('transfers-error').exists()).toBe(false)
    expect(ids()).toEqual(['T1'])
  })
})

describe('each row (V4)', () => {
  const running = (over: Partial<Transfer> = {}) =>
    transfer('T1', {
      state: 'running',
      doneBytes: 1_572_864,
      bytes: 10_485_760,
      speed: MB,
      eta: 8,
      ...over,
    })
  const progress = (speed: string, eta: string) =>
    texts.transferProgress(texts.fileSize(1_572_864), texts.fileSize(10_485_760), 15, speed, eta)

  it('names, directions and progress', async () => {
    await panelWith(
      running({ count: 3 }),
      transfer('T2', { from: 'local', to: 'm1', name: 'notes.txt' }),
      running({ id: 'T3', speed: null, eta: null }),
    )
    await openList()
    expect(lineOf('T1', 'name')).toBe('data and 2 more')
    expect(lineOf('T2', 'name')).toBe('notes.txt')
    expect(lineOf('T1', 'direction')).toBe('linux-41 → This computer')
    expect(lineOf('T2', 'direction')).toBe('This computer → linux-41')
    expect(lineOf('T1', 'progress')).toBe('1.5 MB / 10.0 MB · 15% · 1.0 MB/s · 8s left')
    expect(lineOf('T1', 'progress')).toBe(
      progress(`${texts.fileSize(MB)}`, texts.elapsed(8000)),
    )
    expect(lineOf('T1', 'state')).toBe('')
    expect(lineOf('T3', 'progress')).toBe('1.5 MB / 10.0 MB · 15% · —/s · — left')
  })

  it('four lines each, every row as high as the others', async () => {
    await panelWith(running(), transfer('T2'), transfer('T3', { state: 'done' }))
    await openList()
    const heights = rows().map((r) => (r.element as HTMLElement).style.height)
    expect(new Set(heights).size).toBe(1)
    for (const r of rows()) {
      const lines = r.findAll('[data-test^=transfer-]').filter((l) => l.element.tagName === 'DIV')
      expect(lines.map((l) => l.attributes('data-test'))).toEqual([
        'transfer-name',
        'transfer-direction',
        'transfer-state',
        'transfer-progress',
      ])
    }
  })

  it('the state of each, with Cancel or Details', async () => {
    const waiting = (id: string, wait: Transfer['wait'], over: Partial<Transfer> = {}) =>
      transfer(id, {
        state: 'waiting',
        wait,
        doneBytes: 1_572_864,
        bytes: 10_485_760,
        ...over,
      })
    await panelWith(
      transfer('Q'),
      waiting('W1', { machine: 'm1', why: 'offline' }),
      waiting('W2', { machine: 'm1', why: 'link' }),
      waiting('W3', { machine: 'm1', why: 'incompatible', need: '0.11.0' }),
      waiting('W4', { machine: 'm1', why: 'updating' }, { speed: MB, eta: 8 }),
      waiting('W5', { machine: 'local', why: 'offline' }),
      transfer('D', { state: 'done' }),
      transfer('P', { state: 'partial', failed: 3 }),
      transfer('F', { state: 'failed' }),
      transfer('C', { state: 'cancelled' }),
    )
    await openList()
    const expected: Record<string, string> = {
      Q: 'Queued',
      W1: 'Waiting — linux-41 is offline',
      W2: 'Waiting — linux-41 is offline',
      W3: 'Waiting — linux-41 needs Hub 0.11.0',
      W4: 'Waiting — linux-41 is updating',
      W5: 'Waiting — This computer is offline',
      D: 'Done',
      P: 'Partly done · 3 failed',
      F: 'Failed',
      C: 'Cancelled',
    }
    for (const [id, text] of Object.entries(expected)) expect(lineOf(id, 'state')).toBe(text)
    for (const id of ['W1', 'W2', 'W3', 'W4', 'W5']) {
      expect(lineOf(id, 'progress')).toBe('1.5 MB / 10.0 MB · 15% · —/s · — left')
    }
    for (const id of ['Q', 'D', 'P', 'F', 'C']) expect(lineOf(id, 'progress')).toBe('')
    const buttons = (id: string) => rowOf(id).findAll('button').map(iconName)
    for (const id of ['Q', 'W1']) expect(buttons(id)).toEqual(['Cancel: data'])
    expect(buttons('D')).toEqual([])
    expect(buttons('C')).toEqual([])
    expect(buttons('P')).toEqual(['Details: data'])
    expect(buttons('F')).toEqual(['Details: data'])
  })

  it('a running row has Cancel', async () => {
    await panelWith(running())
    await openList()
    expect(rowOf('T1').findAll('button').map(iconName)).toEqual(['Cancel: data'])
  })
})

describe('cancelling and clearing (V5, V12)', () => {
  it('Cancel and Clear finished ask the core; Clear finished is off with nothing finished', async () => {
    await panelWith(transfer('T1', { state: 'running' }))
    answer('POST /api/transfers/T1/cancel', {
      status: 200,
      body: { transfer: transfer('T1', { state: 'cancelled' }) },
    })
    answer('POST /api/transfers/clear', { status: 200, body: { cleared: ['T1'] } })
    await openList()
    const clear = () => wrapper.get('[data-test=transfers-clear]')
    expect(iconName(clear())).toBe('Clear finished')
    expect(clear().attributes('data-tip')).toBe('Clear finished')
    expect(clear().attributes()).toHaveProperty('disabled')

    expect(rowOf('T1').get('[data-test=transfer-cancel]').attributes('data-tip')).toBe('Cancel')
    await rowOf('T1').get('[data-test=transfer-cancel]').trigger('click')
    await settle()
    expect(posted('/api/transfers/T1/cancel')).toBe(1)
    expect(lineOf('T1', 'state')).toBe('Cancelled')
    expect(clear().attributes()).not.toHaveProperty('disabled')

    await clear().trigger('click')
    await settle()
    expect(posted('/api/transfers/clear')).toBe(1)
    expect(byTest('transfers-empty').exists()).toBe(true)
  })

  it('their buttons are off while asked; an error says why, Unreachable says nothing more', async () => {
    await panelWith(transfer('T1', { state: 'running' }), transfer('T2', { state: 'done' }))
    const cancel = later()
    const clearing = later()
    answer('POST /api/transfers/T1/cancel', cancel.reply, 'network-error')
    answer('POST /api/transfers/clear', clearing.reply)
    await openList()
    const cancelBtn = () => rowOf('T1').get('[data-test=transfer-cancel]')
    const clear = () => wrapper.get('[data-test=transfers-clear]')

    await cancelBtn().trigger('click')
    await settle()
    expect(cancelBtn().attributes()).toHaveProperty('disabled')
    cancel.give(error(409, 'TRANSFER_OVER', 'This transfer already ended.'))
    await settle()
    expect(cancelBtn().attributes()).not.toHaveProperty('disabled')
    expect(byTest('transfers-action-error').text()).toBe('This transfer already ended.')

    await clear().trigger('click')
    await settle()
    expect(clear().attributes()).toHaveProperty('disabled')
    expect(byTest('transfers-action-error').exists()).toBe(false)
    clearing.give(error(500, 'INTERNAL', 'Could not clear.'))
    await settle()
    expect(clear().attributes()).not.toHaveProperty('disabled')
    expect(byTest('transfers-action-error').text()).toBe('Could not clear.')

    await cancelBtn().trigger('click')
    await settle()
    expect(byTest('transfers-action-error').exists()).toBe(false)
  })
})

describe('following the events (V6)', () => {
  it('a new one on top, progress in place, cleared ones gone; one list for every user', async () => {
    await panelWith(transfer('T1', { state: 'running' }), transfer('T2', { state: 'done' }))
    await openList()
    expect(ids()).toEqual(['T1', 'T2'])

    await changed({ transfer: transfer('T3') })
    expect(ids()).toEqual(['T3', 'T1', 'T2'])

    await changed({
      transfer: transfer('T1', { state: 'running', doneBytes: 5, bytes: 10, speed: 1, eta: 5 }),
    })
    expect(lineOf('T1', 'progress')).toBe(
      texts.transferProgress('5 B', '10 B', 50, '1 B', texts.elapsed(5000)),
    )

    await changed({ cleared: ['T2'] })
    expect(ids()).toEqual(['T3', 'T1'])

    expect(transfers()).toBe(transfers())
    expect(transfers().value.map((t) => t.id)).toEqual(ids())
  })
})

describe('Details (V7)', () => {
  const RESULTS = 'GET /api/transfers/T1/results'
  const items = {
    status: 200,
    body: {
      items: [
        { rel: 'a/train.log', error: { code: 'CHANGED', message: 'changed while copying' } },
        { rel: 'b/x', error: { code: 'IN_USE', message: 'The file is in use.' } },
        {
          rel: 'l',
          error: { code: 'LINK_UNSUPPORTED', message: 'link not copied (points to /mnt/x)' },
        },
        { rel: 'data/a:b.png', savedAs: 'data/a_b.png' },
      ],
    },
  }
  const dialog = () => document.querySelector('dialog[open]')
  const detailsOf = (id: string) => rowOf(id).get('[data-test=transfer-details]')

  async function openDetails(id: string) {
    expect(detailsOf(id).attributes('data-tip')).toBe('Details')
    ;(detailsOf(id).element as HTMLElement).focus()
    await detailsOf(id).trigger('click')
    await settle()
  }

  it('lists each item with why; closing gives the focus back to Details', async () => {
    await panelWith(transfer('T1', { state: 'partial', failed: 3, count: 2 }))
    answer(RESULTS, items)
    await openList()
    await openDetails('T1')
    expect(calls.filter((c) => `${c.method} ${c.path}` === RESULTS)).toHaveLength(1)
    expect(dialog()?.querySelector('h2')?.textContent?.trim()).toBe('data and 1 more')
    const lines = [...dialog()!.querySelectorAll('[data-test=transfer-details-line]')].map((l) =>
      l.textContent?.trim(),
    )
    expect(lines).toEqual([
      'train.log — changed while copying',
      'x — in use by another program',
      'l — link not copied (points to /mnt/x)',
      'a:b.png — saved as a_b.png',
    ])

    const close = dialog()!.querySelector<HTMLButtonElement>(`[aria-label="${texts.close}"]`)!
    close.click()
    await settle()
    expect(dialog()).toBe(null)
    expect(document.activeElement).toBe(detailsOf('T1').element)
  })

  it('unreadable: says so, and Retry reads again', async () => {
    await panelWith(transfer('T1', { state: 'failed' }))
    answer(RESULTS, error(500, 'INTERNAL', 'Broken.'), items)
    await openList()
    await openDetails('T1')
    const box = () => dialog()!.querySelector('[data-test=transfer-details-error]')
    expect(box()?.textContent).toContain("Can't load transfers.")
    box()!.querySelector('button')!.click()
    await settle()
    expect(box()).toBe(null)
    expect(dialog()!.querySelectorAll('[data-test=transfer-details-line]')).toHaveLength(4)
  })
})

describe('`?transfers` (V8)', () => {
  async function openAt(path: string) {
    remote({ name: 'linux-41', features: FEATURES })
    answer('GET /api/transfers', listed(transfer('T1')))
    answer(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
    expect(rightPanel.open).toBe(false)
    await open(path)
  }

  it('opens the panel on the list, and the query goes', async () => {
    await openAt('/sessions/S1?transfers&x=1#h')
    expect(rightPanelShown.value).toBe(true)
    expect(transfersView.open).toBe(true)
    expect(byTest('transfers').exists()).toBe(true)
    expect(router.currentRoute.value.query).toEqual({ x: '1' })
    expect(router.currentRoute.value.path).toBe('/sessions/S1')
    expect(router.currentRoute.value.hash).toBe('#h')
  })

  it('on a narrow screen too: the drawer opens', async () => {
    setScreenWidth(375)
    setWidth(375)
    await openAt('/?transfers')
    expect(ui.rightDrawer).toBe(true)
    expect(transfersView.open).toBe(true)
    expect('transfers' in router.currentRoute.value.query).toBe(false)
  })

  it('already open: nothing moves', async () => {
    await openAt('/sessions/S1?transfers')
    await hello()
    const focused = rows()[0]!.element as HTMLElement
    focused.focus()
    await router.push('/sessions/S1?transfers')
    await settle()
    expect(transfersView.open).toBe(true)
    expect(rightPanelShown.value).toBe(true)
    expect(document.activeElement).toBe(focused)
    expect('transfers' in router.currentRoute.value.query).toBe(false)
  })
})

describe('behind another view of the side panel', () => {
  it('stays scrolled as it was', async () => {
    const remove = addRightView({
      id: 'git',
      icon: 'branch',
      label: 'Other',
      count: () => 0,
      countLabel: () => '',
      shown: () => true,
      component: { render: () => null },
    })
    await panelWith(...Array.from({ length: 60 }, (_, i) => transfer(`T${i}`)))
    await openList()
    const list = wrapper.get('[data-test=transfers-list]').element
    const scrollTo = async (top: number) => {
      list.scrollTop = top
      list.dispatchEvent(new Event('scroll'))
      await settle()
    }
    await scrollTo(1680)
    showRight('git')
    await settle()
    await scrollTo(0)
    showRight('files')
    await settle()
    expect(wrapper.get('[data-test=transfers-list]').element).toBe(list)
    expect(list.scrollTop).toBe(1680)
    remove()
  })
})

describe('with more file lists than the main one (PRD-43)', () => {
  const MANY = Array.from({ length: 200 }, (_, i) => file(`f${i}`))
  const columns = () => wrapper.get('[data-test=files-columns]').element as HTMLElement
  const treeOf = (id: string) => listOf(id).get('[data-test=tree]').element as HTMLElement
  const elsewhere = () => document.querySelector<HTMLElement>('[data-test=files-button]')!

  const edges = () =>
    wrapper
      .findAll('[data-test=right-resize]')
      .filter((e) => !columns().contains(e.element))
  const cols = () =>
    (byTest('sidebar').element.parentElement as HTMLElement).style.getPropertyValue('--rail-cols')
  async function drag(el: HTMLElement, by: number) {
    el.setPointerCapture = () => {}
    const fire = (type: string, clientX: number) =>
      el.dispatchEvent(new MouseEvent(type, { clientX, button: 0, bubbles: true }))
    fire('pointerdown', 700)
    fire('pointermove', 700 + by)
    fire('pointerup', 700 + by)
    await settle()
  }

  async function three() {
    answer('GET /api/files/trash', { status: 200, body: { items: [] } })
    answer(LIST('/w/x'), page('/w/x', MANY, { parent: '/w' }))
    await panelWith(transfer('T1'))
    const here = addPane({ machine: 'local', path: '/w/x' })
    const there = addPane({ machine: 'm1', path: '/r/x' })
    await settle()
    return { here, there }
  }

  it('covers them all, their tops too; Back finds each as it was (V18)', async () => {
    const { here } = await three()
    transferPlanning.value = true
    openTrash('main')
    treeOf(here).scrollTop = 840
    treeOf(here).dispatchEvent(new Event('scroll'))
    columns().scrollLeft = 120
    await settle()
    const places = JSON.stringify([panes.main.location, ...panes.extra.map((p) => p.location)])

    await openList()
    expect(shown(columns())).toBe(false)
    expect(columns().querySelector('[data-test=transfers]')).toBe(null)
    expect(wrapper.findAll('[data-test=transfers]')).toHaveLength(1)
    expect(byTest('transfer-planning').exists()).toBe(true)
    // A browser puts `scrollTop` back to 0 while the element is hidden.
    treeOf(here).scrollTop = 0
    treeOf(here).dispatchEvent(new Event('scroll'))
    columns().scrollLeft = 0

    await back()
    transferPlanning.value = false
    expect(shown(columns())).toBe(true)
    expect(JSON.stringify([panes.main.location, ...panes.extra.map((p) => p.location)])).toBe(places)
    expect(treeOf(here).scrollTop).toBe(840)
    expect(columns().scrollLeft).toBe(120)
    expect(trashOpen('main')).toBe(true)
    expect(listOf('main').find('[data-test=trash]').exists()).toBe(true)
    expect(document.activeElement).toBe(button().element)
  })

  it('the panel’s left edge still sets the main list’s width; Back finds the others as wide as before', async () => {
    setWidth(1700)
    const { here, there } = await three()
    setPaneWidth(here, 300)
    await openList()
    expect(edges()).toHaveLength(1)
    const edge = edges()[0]!
    const widths = () => [rightPanel.width, paneWidth(here), paneWidth(there)]

    await drag(edge.element as HTMLElement, 40)
    expect(widths()).toEqual([240, 300, 280])
    expect(cols()).toBe('280px minmax(0,1fr) 820px')
    await edge.trigger('keydown', { key: 'ArrowRight' })
    expect(widths()).toEqual([224, 300, 280])
    expect(edge.attributes('aria-valuenow')).toBe('224')
    await edge.trigger('dblclick')
    expect(widths()).toEqual([280, 300, 280])
    await edge.trigger('keydown', { key: 'Home' })

    await back()
    expect(widths()).toEqual([220, 300, 280])
    expect(wrapper.findAll('[data-test=right-resize]')).toHaveLength(1)
  })

  it('where the lists do not fit, the edge moves the panel or changes nothing', async () => {
    setWidth(1540)
    const { here } = await three()
    await openList()
    const edge = edges()[0]!
    const el = edge.element as HTMLElement
    expect(cols()).toBe('280px minmax(0,1fr) 780px')
    expect(edge.attributes('aria-valuenow')).toBe('220')

    setPaneWidth(here, 240)
    await settle()
    expect(edge.attributes('aria-valuenow')).toBe('260')
    await drag(el, -50)
    await edge.trigger('keydown', { key: 'End' })
    await edge.trigger('dblclick')
    expect(rightPanel.width).toBe(280)
    expect(cols()).toBe('280px minmax(0,1fr) 780px')
    await drag(el, 30)
    expect(rightPanel.width).toBe(230)
    expect(cols()).toBe('280px minmax(0,1fr) 750px')
    await drag(el, -200)
    expect(rightPanel.width).toBe(260)
    expect(cols()).toBe('280px minmax(0,1fr) 780px')

    setPaneWidth(here, 480)
    await settle()
    expect(edges()).toHaveLength(0)
  })

  it('opened with the focus nowhere, Back gives it to the main tree', async () => {
    await three()
    ;(document.activeElement as HTMLElement | null)?.blur()
    openTransfers()
    await settle()
    await back()
    expect(document.activeElement).toBe(
      listOf('main').get('[data-test=tree-item][tabindex="0"]').element,
    )
  })

  it.each([false, true])(
    'the last of them gone, it stays open in the main one; focus in it: %s',
    async (inside) => {
      await panelWith(transfer('T1'))
      addPane({ machine: 'm1', path: '/r/x' })
      await settle()
      openTrash('main')
      answer('GET /api/files/trash', { status: 200, body: { items: [] } })
      await openList()
      if (!inside) elsewhere().focus()
      await machineEvent('machine.removed', { id: 'm1', name: 'linux-41' })
      expect(panes.extra).toEqual([])
      expect(transfersView.open).toBe(true)
      expect(wrapper.findAll('[data-test=transfers]')).toHaveLength(1)
      expect(listOf('main').find('[data-test=transfers]').exists()).toBe(true)
      expect(listOf('main').find('[data-test=trash]').exists()).toBe(false)
      expect(shown(columns())).toBe(true)
      expect(document.activeElement).toBe(inside ? rows()[0]!.element : elsewhere())
    },
  )
})
