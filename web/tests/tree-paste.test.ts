// Cut, copy and paste in the files panel's tree (PRD-38 C6b): the items of the menu and of the
// selection bar, what was cut showing faded, Escape, and the selection gone with a new root while
// what was cut or copied stays (V1–V4, V15).
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { clipboard, setClipboard } from '../src/files/clipboard'
import type { Job } from '../src/files/jobs'
import { hideNotice } from '../src/files/notice'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, error, settle, useFakeCore, wrapper } from './harness'
import {
  byTest,
  dir,
  file,
  hello,
  itemOf,
  LIST,
  menuItems,
  openMenu,
  sent,
  openPanel,
  page,
  pick,
  remote,
  rowOf,
  signedIn,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  setClipboard(null)
})
afterEach(() => {
  closeRightPanel()
  setClipboard(null)
  hideNotice()
})

const JOBS = 'POST /api/files/jobs'
const job = (over: Partial<Job> = {}): Job => ({
  id: 'J1',
  op: 'move',
  dest: '/w/p/docs',
  state: 'checking',
  conflicts: [],
  done: 0,
  ok: 0,
  total: 0,
  bytes: 0,
  totalBytes: 0,
  current: null,
  results: [],
  at: 1,
  ...over,
})
const started = (over: Partial<Job> = {}) => ({ status: 200, body: { job: job(over) } })
const noticeText = () => byTest('file-notice-text').text()
async function details() {
  await byTest('file-notice-details').trigger('click')
  return wrapper.findAll('[data-test=file-notice-list] li').map((li) => li.text())
}

const P = page(
  '/w/p',
  [
    dir('docs'),
    dir('hub', { lock: 'hub', inside: true }),
    dir('up', { lock: 'hub', inside: false }),
    file('a.txt'),
    file('b.txt'),
    file('c.txt'),
  ],
  { parent: '/w' },
)

async function local() {
  signedIn()
  answer(LIST('/w/p'), P)
  await openPanel()
}

const click = async (path: string, keys: { ctrlKey?: boolean } = {}) => {
  await itemOf(path).trigger('click', keys)
  await settle()
}
const barButtons = () =>
  byTest('selection-bar')
    .findAll('[data-action]')
    .map((b) => b.text())
const barAction = (id: string) => wrapper.get(`[data-test=selection-bar] [data-action=${id}]`)
const faded = () =>
  wrapper.findAll('[data-test=tree-row][data-cut]').map((r) => r.attributes('data-path'))

describe('the items (V1)', () => {
  it('files and folders have Copy and Cut; several selected, the bar has them too', async () => {
    await local()
    await openMenu('/w/p/a.txt')
    expect(menuItems()).toEqual(['Rename', 'Copy', 'Cut', 'Download', 'Delete'])
    await openMenu('/w/p/docs')
    expect(menuItems().slice(0, 3)).toEqual(['Rename', 'Copy', 'Cut'])
    await click('/w/p/a.txt', { ctrlKey: true })
    await click('/w/p/docs', { ctrlKey: true })
    expect(barButtons()).toEqual(['Copy', 'Cut', 'Download', 'Delete'])
  })

  it('a protected item has Copy but not Cut', async () => {
    await local()
    await openMenu('/w/p/hub')
    expect(menuItems()).toContain('Copy')
    expect(menuItems()).not.toContain('Cut')
    await openMenu('/w/p/up')
    expect(menuItems()).toContain('Copy')
    expect(menuItems()).not.toContain('Cut')
  })

  it('a folder has Paste once something of this machine was cut or copied', async () => {
    await local()
    await openMenu('/w/p/docs')
    expect(menuItems()).not.toContain('Paste')
    await openMenu('/w/p/a.txt')
    await pick('Copy')
    await openMenu('/w/p/docs')
    expect(menuItems().slice(0, 4)).toEqual(['Rename', 'Copy', 'Cut', 'Paste'])
    await openMenu('/w/p/b.txt')
    expect(menuItems()).not.toContain('Paste')
  })

  it('not what another machine cut, nor into a folder nothing may be put in', async () => {
    await local()
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/r/x/a.txt'] })
    await openMenu('/w/p/docs')
    expect(menuItems()).not.toContain('Paste')

    setClipboard({ machine: 'local', op: 'move', paths: ['/w/p/a.txt'] })
    await openMenu('/w/p/hub')
    expect(menuItems()).not.toContain('Paste')
    // Protected, but it takes items: offered all the same.
    await openMenu('/w/p/up')
    expect(menuItems()).toContain('Paste')
  })

  it('a Hub that cannot change files has neither', async () => {
    remote({ features: ['files'], remoteVersion: '0.8.2' })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('d'), file('a.txt')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openMenu('/r/x/a.txt')
    expect(menuItems()).toEqual(['Download'])
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/r/x/a.txt'] })
    await openMenu('/r/x/d')
    expect(menuItems()).not.toContain('Copy')
    expect(menuItems()).not.toContain('Cut')
    expect(menuItems()).not.toContain('Paste')
  })
})

describe('what was cut (V2)', () => {
  it('shows faded until Escape on the tree calls it off; the selection goes', async () => {
    await local()
    await click('/w/p/a.txt', { ctrlKey: true })
    await click('/w/p/b.txt', { ctrlKey: true })
    await barAction('cut').trigger('click')
    await settle()
    expect(byTest('selection-bar').exists()).toBe(false)
    expect(faded()).toEqual(['/w/p/a.txt', '/w/p/b.txt'])
    expect(rowOf('/w/p/a.txt').classes()).toContain('opacity-50')
    expect(rowOf('/w/p/c.txt').classes()).not.toContain('opacity-50')
    expect(clipboard.value).toEqual({
      machine: 'local',
      op: 'move',
      paths: ['/w/p/a.txt', '/w/p/b.txt'],
    })

    const item = itemOf('/w/p/c.txt')
    ;(item.element as HTMLElement).focus()
    await item.trigger('keydown', { key: 'Escape' })
    await settle()
    expect(faded()).toEqual([])
    expect(clipboard.value).toBeNull()
  })

  it('Copy does not fade anything', async () => {
    await local()
    await openMenu('/w/p/a.txt')
    await pick('Copy')
    expect(faded()).toEqual([])
    expect(clipboard.value).toEqual({ machine: 'local', op: 'copy', paths: ['/w/p/a.txt'] })
  })
})

describe('a new root (V15)', () => {
  it('clears the selection; what was cut or copied stays, and still shows faded', async () => {
    await local()
    answer(LIST('/w/p/docs'), page('/w/p/docs', [dir('in'), file('x.txt')], { parent: '/w/p' }))
    await click('/w/p/docs')
    await openMenu('/w/p/docs/x.txt')
    await pick('Cut')
    await click('/w/p/b.txt', { ctrlKey: true })
    await click('/w/p/c.txt', { ctrlKey: true })
    expect(byTest('selection-bar').exists()).toBe(true)

    await openMenu('/w/p/docs')
    await pick('Set as root')
    expect(byTest('selection-bar').exists()).toBe(false)
    expect(clipboard.value).toEqual({ machine: 'local', op: 'move', paths: ['/w/p/docs/x.txt'] })
    expect(faded()).toEqual(['/w/p/docs/x.txt'])
    await openMenu('/w/p/docs/in')
    expect(menuItems()).toContain('Paste')
  })
})

describe('pasting (V3)', () => {
  it('what was cut moves, once: it is gone from the clipboard and shows faded no more', async () => {
    await local()
    await click('/w/p/a.txt', { ctrlKey: true })
    await click('/w/p/b.txt', { ctrlKey: true })
    await barAction('cut').trigger('click')
    await settle()
    answer(JOBS, started())
    await openMenu('/w/p/docs')
    await pick('Paste')
    expect(sent(JOBS)).toEqual([
      { op: 'move', sources: ['/w/p/a.txt', '/w/p/b.txt'], dest: '/w/p/docs' },
    ])
    expect(clipboard.value).toBeNull()
    expect(faded()).toEqual([])
    await openMenu('/w/p/docs')
    expect(menuItems()).not.toContain('Paste')
  })

  it('what was copied copies, and can be pasted again', async () => {
    await local()
    await openMenu('/w/p/a.txt')
    await pick('Copy')
    answer(JOBS, started({ op: 'copy' }))
    await openMenu('/w/p/docs')
    await pick('Paste')
    await openMenu('/w/p/up')
    await pick('Paste')
    expect(sent(JOBS)).toEqual([
      { op: 'copy', sources: ['/w/p/a.txt'], dest: '/w/p/docs' },
      { op: 'copy', sources: ['/w/p/a.txt'], dest: '/w/p/up' },
    ])
    expect(clipboard.value).toEqual({ machine: 'local', op: 'copy', paths: ['/w/p/a.txt'] })
  })
})

describe('a paste that does not start (V4)', () => {
  it("says the core's reason, and what was cut stays", async () => {
    await local()
    await openMenu('/w/p/docs')
    await pick('Cut')
    answer(JOBS, error(400, 'INTO_ITSELF', "Can't move a folder into itself."))
    await openMenu('/w/p/docs')
    await pick('Paste')
    expect(noticeText()).toBe('Moved 0 of 1. 1 failed.')
    expect(await details()).toEqual(["docs — Can't move a folder into itself."])
    expect(clipboard.value).toEqual({ machine: 'local', op: 'move', paths: ['/w/p/docs'] })
    expect(faded()).toEqual(['/w/p/docs'])
  })

  it('more than a job takes: says so without asking the core', async () => {
    await local()
    const many = Array.from({ length: 1001 }, (_, i) => `/w/p/f${i}`)
    setClipboard({ machine: 'local', op: 'copy', paths: many })
    await openMenu('/w/p/docs')
    await pick('Paste')
    expect(sent(JOBS)).toEqual([])
    expect(noticeText()).toBe('Copied 0 of 1001. 1001 failed.')
    expect((await details())[0]).toBe('f0 — Select at most 1000 items to paste.')
    expect(clipboard.value?.paths).toHaveLength(1001)
  })
})
