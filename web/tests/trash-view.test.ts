// Recently deleted (PRD-38 C8): opening it from Places and going back, the list and its states,
// following `files.trash`, restoring, deleting for good and emptying, and when it cannot be used.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import type { DirEntry } from '../src/files/api'
import type { TrashItem } from '../src/files/manage'
import { hideNotice } from '../src/files/notice'
import { panes, setMachine, setRoot, toggleExpanded } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { trashOpen } from '../src/files/trashView'
import { texts } from '../src/texts'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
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
import { iconName } from './tree-helpers'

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

const ROW = 52
const when = (at: number) =>
  new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' }).format(at)
const AT = Date.UTC(2026, 11, 20, 9, 30)
const item = (id: string, over: Partial<TrashItem> = {}): TrashItem => ({
  id,
  name: `${id}.txt`,
  original: `/w/p/${id}.txt`,
  kind: 'file',
  size: 10,
  at: AT,
  reason: 'deleted',
  ...over,
})
const trash = (...items: TrashItem[]) => ({ status: 200, body: { items } })
const listed = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key).length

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
    expect(byTest('tree').exists()).toBe(true)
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
    expect(trashOpen('main')).toBe(true)
    setRoot(panes.main, '/w')
    await settle()
    expect(byTest('trash').exists()).toBe(false)
    expect(shown(tree().element)).toBe(true)

    await openTrash()
    expect(byTest('trash').exists()).toBe(true)
    setMachine(panes.main, 'local')
    await settle()
    expect(panes.main.location?.machine).toBe('local')
    expect(byTest('trash').exists()).toBe(false)
  })
})

describe('when it cannot be used (V10)', () => {
  it('a machine offline: the way in is off, and an open view says so with nothing to press', async () => {
    remote()
    answer(TRASH('m1'), trash(item('A')))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openTrash()
    expect(byTest('trash-blocked').exists()).toBe(false)

    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    expect(byTest('trash-blocked').text()).toBe(texts.filesOffline('box'))
    expect(wrapper.findAll('[data-test=trash-row]')).toHaveLength(1)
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

const rows = () => wrapper.findAll('[data-test=trash-row]')
const rowNames = () => rows().map((r) => r.get('[data-test=trash-name]').text())

async function trashEvent(machine = 'local') {
  lastSocket().serverSend({ machine, seq: ++seq, type: 'files.trash', session: null, data: {} })
  await settle()
}

describe('the list (V2, V3, V4)', () => {
  it('loading, then empty', async () => {
    signedInWith([S1])
    const reading = later()
    answer(TRASH(), reading.reply)
    await openPanel()
    await openTrash()
    expect(byTest('trash-loading').text()).toBe(texts.loading)
    reading.give(trash())
    await settle()
    expect(byTest('trash-loading').exists()).toBe(false)
    expect(byTest('trash-empty').text()).toBe('The trash is empty.')
  })

  it("can't load: says so with the core's reason, and Retry reads it again", async () => {
    signedInWith([S1])
    answer(
      TRASH(),
      error(500, 'TRASH_UNREADABLE', 'The trash index cannot be read.'),
      trash(item('A')),
    )
    await openPanel()
    await openTrash()
    expect(byTest('trash-error').text()).toContain("Can't load the trash.")
    expect(byTest('trash-error-message').text()).toBe('The trash index cannot be read.')
    await wrapper.get('[data-test=trash-retry]').trigger('click')
    await settle()
    expect(listed(TRASH())).toBe(2)
    expect(byTest('trash-error').exists()).toBe(false)
    expect(rowNames()).toEqual(['A.txt'])
  })

  it('each row: name, size, where it was, deleted or replaced and when, and its buttons', async () => {
    signedInWith([S1])
    const later1 = AT + 3_600_000
    answer(
      TRASH(),
      trash(
        item('B', { name: 'report.md', original: '/w/p/docs/report.md', size: 12_288, at: later1 }),
        item('A', { name: 'build', kind: 'dir', original: '/w/p/build', size: null, reason: 'replaced' }),
      ),
    )
    await openPanel()
    await openTrash()
    expect(rowNames()).toEqual(['report.md', 'build'])
    const [b, a] = rows()
    expect(b!.get('[data-test=trash-size]').text()).toBe('12.0 KB')
    expect(b!.get('[data-test=trash-when]').text()).toBe(`Deleted ${when(later1)}`)
    expect(b!.get('[data-test=trash-where]').text()).toBe('/w/p/docs')
    expect(a!.get('[data-test=trash-size]').text()).toBe('…')
    expect(a!.get('[data-test=trash-when]').text()).toBe(`Replaced ${when(AT)}`)
    expect(a!.get('[data-test=trash-where]').text()).toBe('/w/p')
    for (const r of [a!, b!]) {
      const name = r.get('[data-test=trash-name]').text()
      const [restore, forever] = [r.get('[data-test=trash-restore]'), r.get('[data-test=trash-delete]')]
      expect(iconName(restore)).toBe(`Restore: ${name}`)
      expect(restore.attributes('data-tip')).toBe('Restore')
      expect(iconName(forever)).toBe(`Delete permanently: ${name}`)
      expect(forever.attributes('data-tip')).toBe('Delete permanently')
    }
  })

  it('a big trash draws only the rows in view, down to the last', async () => {
    signedInWith([S1])
    answer(TRASH(), trash(...Array.from({ length: 3000 }, (_, i) => item(`i${i}`))))
    await openPanel()
    await openTrash()
    expect(rows().length).toBeGreaterThan(0)
    expect(rows().length).toBeLessThan(100)
    const list = wrapper.get('[data-test=trash-list]').element as HTMLElement
    list.scrollTop = 3000 * ROW - window.innerHeight
    list.dispatchEvent(new Event('scroll'))
    await settle()
    expect(rows().length).toBeLessThan(100)
    expect(rowNames()).toContain('i2999.txt')
    expect(rowNames()).not.toContain('i0.txt')
  })
})

describe('following the trash (V9)', () => {
  it("reads again on this machine's files.trash while open; not on another's, not once closed", async () => {
    remote()
    answer(TRASH('m1'), trash(item('A')), trash(item('N'), item('A')))
    answer(TRASH(), trash())
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openTrash()
    expect(listed(TRASH('m1'))).toBe(1)

    await trashEvent('local')
    expect(listed(TRASH('m1'))).toBe(1)
    await trashEvent('m1')
    expect(listed(TRASH('m1'))).toBe(2)
    expect(rowNames()).toEqual(['N.txt', 'A.txt'])

    await wrapper.get('[data-test=trash-back]').trigger('click')
    await settle()
    await trashEvent('m1')
    expect(listed(TRASH('m1'))).toBe(2)
    expect(listed(TRASH())).toBe(0)
  })

  it('keeps the first row fully in view where it was when rows come above it', async () => {
    signedInWith([S1])
    const before = Array.from({ length: 60 }, (_, i) => item(`i${i}`))
    answer(TRASH(), trash(...before), trash(item('n0'), item('n1'), ...before))
    await openPanel()
    await openTrash()
    const list = wrapper.get('[data-test=trash-list]').element as HTMLElement
    list.scrollTop = 20 * ROW + 10
    list.dispatchEvent(new Event('scroll'))
    await settle()
    await trashEvent()
    // Row 21 was the first fully in view, 42px down; two rows came above it.
    expect(list.scrollTop).toBe(20 * ROW + 10 + 2 * ROW)
  })
})

const RESTORE = 'POST /api/files/trash/restore'
const FOREVER = 'POST /api/files/trash/delete'
const EMPTY = 'POST /api/files/trash/empty'
const bodiesOf = (key: string) =>
  calls.filter((c) => `${c.method} ${c.path}` === key).map((c) => c.body)
const rowOf = (id: string) => wrapper.get(`[data-test=trash-row][data-id="${id}"]`)
const notice = () => byTest('file-notice-text')
const dialogTitle = () => wrapper.get('dialog h2').text()

describe('restoring (V5, V6, V7)', () => {
  it("restores the row's item through the shared flow, says so, and reads the trash again", async () => {
    signedInWith([S1])
    answer(TRASH(), trash(item('A', { name: 'report.md' })), trash())
    answer(RESTORE, { status: 200, body: { items: [{ id: 'A', path: '/w/p/report.md' }] } })
    await openPanel()
    await openTrash()
    await rowOf('A').get('[data-test=trash-restore]').trigger('click')
    await settle()
    expect(bodiesOf(RESTORE)).toEqual(['{"ids":["A"]}'])
    expect(notice().text()).toBe('Restored report.md.')
    expect(listed(TRASH())).toBe(2)
    expect(byTest('trash-empty').exists()).toBe(true)
  })

  it("keeps that row's buttons off while it is restored, then reads the trash again", async () => {
    signedInWith([S1])
    answer(TRASH(), trash(item('A'), item('B')))
    const restoring = later()
    answer(RESTORE, restoring.reply)
    await openPanel()
    await openTrash()
    await rowOf('A').get('[data-test=trash-restore]').trigger('click')
    await settle()
    for (const b of ['trash-restore', 'trash-delete']) {
      expect(rowOf('A').get(`[data-test=${b}]`).attributes()).toHaveProperty('disabled')
      expect(rowOf('B').get(`[data-test=${b}]`).attributes()).not.toHaveProperty('disabled')
    }
    expect(listed(TRASH())).toBe(1)
    restoring.give({ status: 200, body: { items: [] } })
    await settle()
    expect(rowOf('A').get('[data-test=trash-restore]').attributes()).not.toHaveProperty('disabled')
    expect(listed(TRASH())).toBe(2)
  })

  it('a part skipped counts as restored; a failure says why; all skipped says nothing', async () => {
    signedInWith([S1])
    answer(TRASH(), trash(item('A', { name: 'report.md' }), item('B', { name: 'b.txt' })))
    answer(
      RESTORE,
      { status: 200, body: { items: [{ id: 'A', path: '/w/p/report.md', partial: true }] } },
      {
        status: 200,
        body: {
          items: [{ id: 'B', error: { code: 'PERMISSION_DENIED', message: 'Access is denied.' } }],
        },
      },
      { status: 200, body: { items: [] } },
    )
    await openPanel()
    await openTrash()
    await rowOf('A').get('[data-test=trash-restore]').trigger('click')
    await settle()
    expect(notice().text()).toBe('Restored report.md.')

    await rowOf('B').get('[data-test=trash-restore]').trigger('click')
    await settle()
    expect(notice().text()).toBe('Restored 0 of 1. 1 failed.')
    await wrapper.get('[data-test=file-notice-details]').trigger('click')
    expect(wrapper.get('[data-test=file-notice-list]').text()).toBe('b.txt — permission denied')

    hideNotice()
    await settle()
    await rowOf('A').get('[data-test=trash-restore]').trigger('click')
    await settle()
    expect(notice().exists()).toBe(false)
  })
})

describe('deleting for good and emptying (V8)', () => {
  it('asks before deleting an item for good; Cancel sends nothing', async () => {
    signedInWith([S1])
    answer(TRASH(), trash(item('A', { name: 'report.md' })), trash())
    answer(FOREVER, { status: 200, body: {} })
    await openPanel()
    await openTrash()
    await rowOf('A').get('[data-test=trash-delete]').trigger('click')
    await settle()
    expect(dialogTitle()).toBe("Delete report.md permanently? This can't be undone.")
    expect(wrapper.get('[data-test=trash-cancel]').text()).toBe('Cancel')
    expect(wrapper.get('[data-test=trash-confirm]').text()).toBe('Delete permanently')
    await wrapper.get('[data-test=trash-cancel]').trigger('click')
    await settle()
    expect(wrapper.find('dialog').exists()).toBe(false)
    expect(listed(FOREVER)).toBe(0)

    await rowOf('A').get('[data-test=trash-delete]').trigger('click')
    await settle()
    await wrapper.get('[data-test=trash-confirm]').trigger('click')
    await settle()
    expect(bodiesOf(FOREVER)).toEqual(['{"ids":["A"]}'])
    expect(listed(TRASH())).toBe(2)
    expect(rows()).toHaveLength(0)
  })

  it("asks before emptying, naming how many; off when there's nothing", async () => {
    signedInWith([S1])
    answer(TRASH(), trash(item('A'), item('B'), item('C')), trash())
    answer(EMPTY, { status: 200, body: {} })
    await openPanel()
    await openTrash()
    const all = () => wrapper.get('[data-test=trash-empty-all]')
    expect(iconName(all())).toBe('Empty trash')
    expect(all().attributes('data-tip')).toBe('Empty trash')
    await all().trigger('click')
    await settle()
    expect(dialogTitle()).toBe('Empty the trash? 3 items will be permanently deleted.')
    await wrapper.get('[data-test=trash-cancel]').trigger('click')
    await settle()
    expect(listed(EMPTY)).toBe(0)

    await all().trigger('click')
    await settle()
    await wrapper.get('[data-test=trash-confirm]').trigger('click')
    await settle()
    expect(bodiesOf(EMPTY)).toEqual(['{}'])
    expect(byTest('trash-empty').exists()).toBe(true)
    expect(all().attributes()).toHaveProperty('disabled')
  })

  it('keeps every button off while emptying', async () => {
    signedInWith([S1])
    answer(TRASH(), trash(item('A'), item('B')))
    answer(EMPTY, 'pending')
    await openPanel()
    await openTrash()
    await wrapper.get('[data-test=trash-empty-all]').trigger('click')
    await settle()
    await wrapper.get('[data-test=trash-confirm]').trigger('click')
    await settle()
    for (const b of wrapper.get('[data-test=trash]').findAll('button')) {
      if (b.attributes('data-test') === 'trash-back') continue
      expect(b.attributes()).toHaveProperty('disabled')
    }
  })
})

describe('the way out, more', () => {
  it('goes back to the tree when Places picks the root shown again', async () => {
    signedInWith([S1])
    answer(TRASH(), trash())
    await openPanel()
    await openTrash()
    // The home folder is the root shown here (the stat of `~` answers `/w/p`).
    await openPlaces()
    await wrapper.get('[data-test=place-home]').trigger('click')
    await settle()
    expect(panes.main.location?.root).toBe('/w/p')
    expect(byTest('trash').exists()).toBe(false)
  })

  it('stays when the tree behind it closes a folder found gone', async () => {
    signedInWith([S1])
    answer(TRASH(), trash())
    answer(LIST('/w/p/d'), page('/w/p/d', []))
    await openPanel()
    toggleExpanded(panes.main, '/w/p/d')
    await settle()
    await openTrash()
    toggleExpanded(panes.main, '/w/p/d')
    await settle()
    expect(panes.main.location?.expanded).toEqual([])
    expect(byTest('trash').exists()).toBe(true)
  })

  it('names one item as one in the Empty trash question', () => {
    expect(texts.emptyTrashAsk(1)).toBe('Empty the trash? 1 item will be permanently deleted.')
    expect(texts.emptyTrashAsk(3)).toBe('Empty the trash? 3 items will be permanently deleted.')
  })
})

describe('the bar above it (V1)', () => {
  it('a typed path that cannot be opened says why while it is open', async () => {
    signedInWith([S1])
    answer(TRASH(), trash())
    await openPanel()
    await openTrash()
    answer('POST /api/files/stat', { status: 200, body: { items: [{ path: '/nope', kind: 'missing' }] } })
    answer(LIST('/nope'), error(400, 'DIR_NOT_FOUND', 'That folder does not exist.'))
    await wrapper.get('[data-test=panel-path]').setValue('/nope')
    await wrapper.get('[data-test=panel-path]').trigger('keydown', { key: 'Enter' })
    await settle()
    expect(byTest('trash').exists()).toBe(true)
    expect(byTest('panel-error').text()).toBe('That folder does not exist.')
  })
})

describe('shown again on a machine gone offline (V10)', () => {
  it("does not stay loading: says it can't load, and reads once the machine is back", async () => {
    remote()
    answer(
      TRASH('m1'),
      trash(item('A')),
      error(503, 'MACHINE_OFFLINE', 'box is offline.'),
      trash(item('A')),
    )
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openTrash()
    closeRightPanel()
    await settle()
    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    openRightPanel()
    await settle()
    expect(byTest('trash-loading').exists()).toBe(false)
    expect(byTest('trash-error').text()).toContain("Can't load the trash.")
    await machineEvent('machine.state', { id: 'm1', state: 'connected' })
    expect(listed(TRASH('m1'))).toBe(3)
    expect(rowNames()).toEqual(['A.txt'])
  })
})
