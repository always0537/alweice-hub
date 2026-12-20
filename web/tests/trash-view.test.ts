// Recently deleted (PRD-38 C8): opening it from Places and going back, the list and its states,
// following `files.trash`, restoring, deleting for good and emptying, and when it cannot be used.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import type { DirEntry } from '../src/files/api'
import { hideNotice } from '../src/files/notice'
import { panelState, setMachine, setRoot } from '../src/files/panel'
import { resetTree } from '../src/files/tree'
import { trashView } from '../src/files/trashView'
import { texts } from '../src/texts'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, lastSocket, open, sessionOf, settle, state, useFakeCore, wrapper } from './harness'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  hideNotice()
})
afterEach(() => {
  closeRightPanel()
})

const at = (m: string) => (m === 'local' ? '' : `/api/machines/${m}`)
const LIST = (path: string, m = 'local') =>
  `GET ${at(m)}/api/files/list?path=${encodeURIComponent(path)}&offset=0`
const TRASH = (m = 'local') => `GET ${at(m)}/api/files/trash`

const file = (name: string): DirEntry => ({ name, kind: 'file', hidden: false })
const page = (path: string, entries: DirEntry[]) => ({
  status: 200,
  body: { path, parent: '/', roots: ['/'], total: entries.length, offset: 0, entries, mtime: 1 },
})
const start = (path: string) => ({ status: 200, body: { items: [{ path, kind: 'dir', mtime: 1 }] } })
const watching = (path: string) => ({
  status: 200,
  body: { lease: 'L1', watching: [path], fallback: [] },
})

const S1 = sessionOf('S1', { cwd: '/w/p' })

const m1: MachineView = {
  id: 'm1',
  name: 'box',
  target: 'wc@box',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.7.0',
  remoteApi: 1,
  features: ['files', 'files-manage'],
}

function signedInWith(sessions: Session[], machines: MachineView[] = []) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  answer('POST /api/files/watch', watching('/w/p'))
  answer('POST /api/files/stat', start('/w/p'))
  answer(LIST('/w/p'), page('/w/p', [file('a.txt')]))
}

/** Machine m1 as `over` says, holding conversation S9 in `/r/x`. */
function remote(over: Partial<MachineView> = {}) {
  signedInWith([S1], [{ ...m1, ...over }])
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S9', { cwd: '/r/x' })], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  answer('GET /api/machines/m1/api/sessions/S9/items', 'pending')
  answer('POST /api/machines/m1/api/files/watch', watching('/r/x'))
  answer('POST /api/machines/m1/api/files/stat', start('/r/x'))
  answer(LIST('/r/x', 'm1'), page('/r/x', [file('b.txt')]))
}

async function hello() {
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: { m1: 'Ra' } },
  })
  await settle()
}
let seq = 0
async function machineEvent(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}

async function openPanel(path = '/sessions/S1') {
  await open(path)
  openRightPanel()
  await settle()
}

const byTest = (t: string) => wrapper.find(`[data-test=${t}]`)
const tree = () => wrapper.get('[data-test=tree]')
const shown = (el: Element) => (el as HTMLElement).style.display !== 'none'

async function openPlaces() {
  await wrapper.get('[data-test=panel-places]').trigger('click')
  await settle()
}

async function openTrash() {
  await openPlaces()
  await wrapper.get('[data-test=place-trash]').trigger('click')
  await settle()
}

describe('the way in and out (V1)', () => {
  it('is the last row of Places; opens in place of the tree, which stays; Back returns', async () => {
    signedInWith([S1])
    answer('GET /api/agents', {
      status: 200,
      body: {
        agents: [
          {
            id: 'A1',
            name: 'A1',
            kind: 'claude',
            kindName: 'Claude Code',
            isDefaultDir: true,
            dirPath: '/h/.claude',
            status: 'ok',
            hint: null,
          },
        ],
      },
    })
    answer('GET /api/agents/A1/recent-folders', 'pending')
    answer(TRASH(), 'pending')
    await openPanel()
    await openPlaces()
    // Still there while the recent folders load.
    expect(byTest('places-loading').exists()).toBe(true)
    const menu = wrapper.get('[data-test=places-menu]')
    const last = menu.findAll('[role=listitem]').at(-1)!
    expect(last.find('[data-test=place-trash]').text()).toBe('Recently deleted')
    expect(last.element.compareDocumentPosition(byTest('places-loading').element)).toBe(
      Node.DOCUMENT_POSITION_PRECEDING,
    )

    await wrapper.get('[data-test=place-trash]').trigger('click')
    await settle()
    expect(wrapper.get('[data-test=panel-places]').attributes('aria-expanded')).toBe('false')
    expect(byTest('trash-title').text()).toBe('Recently deleted')
    expect(document.activeElement).toBe(byTest('trash-title').element)
    expect(tree().exists()).toBe(true)
    expect(shown(tree().element)).toBe(false)

    await wrapper.get('[aria-label="Back to files"]').trigger('click')
    await settle()
    expect(byTest('trash').exists()).toBe(false)
    expect(shown(tree().element)).toBe(true)
    expect(document.activeElement).toBe(wrapper.get('[data-test=panel-places]').element)
  })

  it('goes back to the tree once the root or the machine changes', async () => {
    remote()
    answer(LIST('/w', 'm1'), page('/w', []))
    answer(TRASH('m1'), 'pending')
    answer(TRASH(), 'pending')
    answer(LIST('~'), page('/home/u', []))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openTrash()
    expect(trashView.open).toBe(true)
    setRoot('/w')
    await settle()
    expect(byTest('trash').exists()).toBe(false)
    expect(shown(tree().element)).toBe(true)

    await openTrash()
    expect(byTest('trash').exists()).toBe(true)
    setMachine('local')
    await settle()
    expect(panelState.location?.machine).toBe('local')
    expect(byTest('trash').exists()).toBe(false)
  })
})

describe('when it cannot be used (V10)', () => {
  it('a machine offline: the way in is off, and an open view says so with nothing to press', async () => {
    remote()
    answer(TRASH('m1'), { status: 200, body: { items: [] } })
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openTrash()
    expect(byTest('trash-blocked').exists()).toBe(false)

    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    expect(byTest('trash-blocked').text()).toBe(texts.filesOffline('box'))
    for (const b of wrapper.get('[data-test=trash]').findAll('button')) {
      if (b.attributes('data-test') === 'trash-back') continue
      expect(b.attributes()).toHaveProperty('disabled')
    }

    await wrapper.get('[data-test=trash-back]').trigger('click')
    await settle()
    await openPlaces()
    const entry = wrapper.get('[data-test=place-trash]')
    expect(entry.attributes('aria-disabled')).toBe('true')
    expect(entry.attributes('data-tip')).toBe(texts.filesOffline('box'))
    await entry.trigger('click')
    await settle()
    expect(byTest('trash').exists()).toBe(false)
  })

  it('an older Hub that cannot manage files: the way in is off, saying why', async () => {
    remote({ features: ['files'] })
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openPlaces()
    const entry = wrapper.get('[data-test=place-trash]')
    expect(entry.attributes('aria-disabled')).toBe('true')
    expect(entry.attributes('data-tip')).toBe(texts.filesManageOutdated('box', '0.7.0'))
    await entry.trigger('click')
    await settle()
    expect(byTest('trash').exists()).toBe(false)
  })
})
