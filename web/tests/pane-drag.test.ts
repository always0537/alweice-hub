// Dragging rows from one file list to another (PRD-43): moved on the same machine, copied with Ctrl
// or to another machine, refused where the two cannot send to each other, what a drop takes from
// rows dragged in from another window, and what the pointer says meanwhile.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { MachineView } from '../src/api'
import { endDragging } from '../src/files/dragging'
import { addPane } from '../src/files/extraPanes'
import type { Job } from '../src/files/jobs'
import { hideNotice, noticeState } from '../src/files/notice'
import { MAIN, panes } from '../src/files/panes'
import { resetPasteResults } from '../src/files/pasteResults'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { give, useAnyCore } from './any-core'
import { answer, settle, useFakeCore, wrapper } from './harness'
import {
  dir,
  file,
  hello,
  LIST,
  listOf,
  m1,
  openPanel,
  page,
  S1,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()
useAnyCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  resetPasteResults()
})
afterEach(() => {
  endDragging()
  panes.extra = []
  closeRightPanel()
  hideNotice()
})

const TYPE = 'application/x-alweice-paths'
const JOBS = 'POST /api/files/jobs'
const PLAN = 'POST /api/transfers/plan'
const job: Job = {
  id: 'J1',
  op: 'move',
  dest: '/w/q',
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
}

/** A browser's DataTransfer: what it carries can be read only as it is dropped. */
class Carried {
  data = new Map<string, string>()
  readable = false
  effectAllowed = 'uninitialized'
  dropEffect = 'none'
  items = []
  files = []
  get types() {
    return [...this.data.keys()]
  }
  setData(type: string, value: string) {
    this.data.set(type, value)
  }
  getData(type: string) {
    return this.readable ? (this.data.get(type) ?? '') : ''
  }
}

function fire(el: Element, type: string, carried: Carried, over: MouseEventInit = {}) {
  const e = new MouseEvent(type, { bubbles: true, cancelable: true, ...over })
  carried.readable = type === 'drop'
  Object.defineProperty(e, 'dataTransfer', { value: carried })
  el.dispatchEvent(e)
  return e
}

/** The main list at `/w/p` here, and one added at `path` of machine `m`; the added one's id. */
async function two(path = '/w/q', m = 'local', over: Partial<MachineView> = {}) {
  signedIn([S1], [{ ...m1, features: ['files', 'files-manage', 'files-transfer'], ...over }])
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  answer(JOBS, { status: 200, body: { job } })
  answer(PLAN, 'pending')
  give(LIST('/w/p'), page('/w/p', [dir('docs'), file('a.txt')], { parent: '/w' }))
  give(LIST('/w/q'), page('/w/q', [dir('sub'), file('q.txt')], { parent: '/w' }))
  give(LIST('/r', 0, 'm1'), page('/r', [dir('sub'), file('r.txt')]))
  await openPanel()
  await hello()
  const id = addPane({ machine: m, path })
  await settle()
  return id
}

const treeOf = (id: string) => listOf(id).get('[data-test=tree]').element as HTMLElement
const rowIn = (id: string, path: string) =>
  listOf(id).get(`[data-test=tree-row][data-path="${path}"]`).element

function drag(id: string, path: string) {
  const carried = new Carried()
  fire(rowIn(id, path), 'dragstart', carried)
  return carried
}

/** Rows as another window's list carries them, or `raw` as it is. */
function fromElsewhere(what: unknown, raw = false) {
  const carried = new Carried()
  carried.setData(TYPE, raw ? String(what) : JSON.stringify(what))
  return carried
}

async function dropOn(el: Element, carried: Carried, keys: MouseEventInit = {}) {
  const over = fire(el, 'dragover', carried, keys)
  fire(el, 'drop', carried, keys)
  await settle()
  return over.defaultPrevented
}

describe('to a list on the same machine (V9)', () => {
  it('moved into the folder, copied with Ctrl; on the empty space, into the root', async () => {
    const id = await two()
    const effects: string[] = []
    for (const [el, keys] of [
      [rowIn(id, '/w/q/sub'), {}],
      [rowIn(id, '/w/q/sub'), { ctrlKey: true }],
      [treeOf(id), {}],
    ] as const) {
      const carried = drag(MAIN, '/w/p/a.txt')
      expect(await dropOn(el, carried, keys)).toBe(true)
      effects.push(carried.dropEffect)
    }
    expect(effects).toEqual(['move', 'copy', 'move'])
    const sources = ['/w/p/a.txt']
    expect(sent(JOBS)).toEqual([
      { op: 'move', sources, dest: '/w/q/sub' },
      { op: 'copy', sources, dest: '/w/q/sub' },
      { op: 'move', sources, dest: '/w/q' },
    ])
  })
})

describe('to a list on another machine (V10)', () => {
  it.each([false, true])('copied, with Ctrl (%s) or without', async (ctrlKey) => {
    const id = await two('/r', 'm1')
    const carried = drag(MAIN, '/w/p/a.txt')
    expect(await dropOn(rowIn(id, '/r/sub'), carried, { ctrlKey })).toBe(true)
    expect(carried.dropEffect).toBe('copy')
    expect(sent(PLAN)).toEqual([
      { op: 'copy', from: 'local', to: 'm1', dest: '/r/sub', paths: ['/w/p/a.txt'], final: true },
    ])
    expect(sent(JOBS)).toEqual([])
  })
})

describe('where the two cannot send to each other (V11)', () => {
  it('cannot be dropped, either way', async () => {
    const id = await two('/r', 'm1', { features: ['files', 'files-manage'] })
    expect(await dropOn(treeOf(id), drag(MAIN, '/w/p/a.txt'))).toBe(false)
    expect(await dropOn(treeOf(MAIN), drag(id, '/r/r.txt'))).toBe(false)
    expect(sent(PLAN)).toEqual([])
    expect(noticeState.notice).toBe(null)
    // Within its own list all the same.
    expect(await dropOn(rowIn(MAIN, '/w/p/docs'), drag(MAIN, '/w/p/a.txt'))).toBe(true)
  })
})

describe('from another window (V12)', () => {
  it('moved on the same machine, copied with Ctrl, copied from another machine', async () => {
    await two()
    const here = { machine: 'local', paths: ['/w/z/z.txt'] }
    expect(await dropOn(treeOf(MAIN), fromElsewhere(here))).toBe(true)
    await dropOn(treeOf(MAIN), fromElsewhere(here), { ctrlKey: true })
    expect(sent(JOBS)).toEqual([
      { op: 'move', sources: ['/w/z/z.txt'], dest: '/w/p' },
      { op: 'copy', sources: ['/w/z/z.txt'], dest: '/w/p' },
    ])
    await dropOn(treeOf(MAIN), fromElsewhere({ machine: 'm1', paths: ['/r/r.txt'] }))
    expect(sent(PLAN)).toEqual([
      { op: 'copy', from: 'm1', to: 'local', dest: '/w/p', paths: ['/r/r.txt'], final: true },
    ])
  })

  it('from a machine that cannot send: the notice says why', async () => {
    await two('/w/q', 'local', { features: ['files', 'files-manage'], remoteVersion: '0.9.0' })
    const there = { machine: 'm1', paths: ['/r/r.txt', '/r/s.txt'] }
    expect(await dropOn(treeOf(MAIN), fromElsewhere(there))).toBe(true)
    const reason = 'B runs Hub 0.9.0. Update it in Machines to copy files between machines.'
    expect(noticeState.notice).toMatchObject({
      text: 'Copied 0 of 2. 2 failed.',
      details: [
        { name: 'r.txt', reason },
        { name: 's.txt', reason },
      ],
    })
    expect(sent(PLAN)).toEqual([])
  })

  it.each([
    'not JSON',
    'null',
    JSON.stringify({ machine: 1, paths: ['/a'] }),
    JSON.stringify({ paths: ['/a'] }),
    JSON.stringify({ machine: 'local', paths: '/a' }),
    JSON.stringify({ machine: 'local', paths: ['/a', 1] }),
    JSON.stringify({ machine: 'local', paths: [] }),
  ])('does nothing with %s', async (raw) => {
    await two()
    await dropOn(treeOf(MAIN), fromElsewhere(raw, true))
    expect([...sent(JOBS), ...sent(PLAN)]).toEqual([])
    expect(noticeState.notice).toBe(null)
  })

  it.each(['dragend', 'pointermove'])('is not taken for the drag before it, over by %s', async (type) => {
    const id = await two('/r', 'm1', { features: ['files', 'files-manage'] })
    drag(MAIN, '/w/p/a.txt')
    const other = fromElsewhere({ machine: 'm1', paths: ['/r/r.txt'] })
    expect(fire(treeOf(id), 'dragover', other).defaultPrevented).toBe(false)
    rowIn(MAIN, '/w/p/a.txt').dispatchEvent(new MouseEvent(type, { bubbles: true }))
    expect(fire(treeOf(id), 'dragover', other).defaultPrevented).toBe(true)
  })
})

describe('the row dragged', () => {
  it('stays drawn while the tree scrolls, until the drag ends', async () => {
    const many = Array.from({ length: 200 }, (_, i) => file(`f${i}`))
    give(LIST('/w/many'), page('/w/many', many, { parent: '/w' }))
    const id = await two('/w/many')
    const row = rowIn(id, '/w/many/f0')
    drag(id, '/w/many/f0')
    treeOf(id).scrollTop = 2800
    treeOf(id).dispatchEvent(new Event('scroll'))
    await settle()
    expect(listOf(id).find('[data-path="/w/many/f1"]').exists()).toBe(false)
    expect(row.isConnected).toBe(true)
    row.dispatchEvent(new MouseEvent('dragend', { bubbles: true }))
    await settle()
    expect(row.isConnected).toBe(false)
  })
})

describe('beside the pointer (V13)', () => {
  const hints = () => wrapper.findAll('[data-test=drop-hint]').map((h) => h.text())
  async function over(el: Element, carried: Carried, init: MouseEventInit = {}) {
    fire(el, 'dragover', carried, init)
    await settle()
    return hints()
  }

  it('Move on the same machine, Copy with Ctrl or on another, once on the page', async () => {
    const id = await two('/r', 'm1')
    const carried = drag(MAIN, '/w/p/a.txt')
    expect(hints()).toEqual([])
    expect(await over(rowIn(MAIN, '/w/p/docs'), carried)).toEqual(['Move'])
    expect(await over(rowIn(MAIN, '/w/p/docs'), carried, { ctrlKey: true })).toEqual(['Copy'])
    expect(await over(treeOf(id), carried)).toEqual(['Copy'])
  })

  it('beside it, on its other side where the window ends', async () => {
    await two()
    const carried = drag(MAIN, '/w/p/a.txt')
    const style = () => wrapper.get<HTMLElement>('[data-test=drop-hint]').element.style
    await over(treeOf(MAIN), carried, { clientX: 100, clientY: 100 })
    expect([style().left, style().top]).toEqual(['114px', '114px'])
    await over(treeOf(MAIN), carried, {
      clientX: window.innerWidth - 10,
      clientY: window.innerHeight - 10,
    })
    expect([style().right, style().bottom]).toEqual(['24px', '24px'])
  })

  it('gone out of the tree, where nothing can be dropped, once dropped, and as the drag ends', async () => {
    give(LIST('/w/hub'), page('/w/hub', [], { parent: '/w', lock: 'inside' }))
    const id = await two('/w/hub')
    const carried = drag(MAIN, '/w/p/a.txt')
    const main = treeOf(MAIN)
    const shows = async () => expect(await over(main, carried)).toEqual(['Move'])

    await shows()
    fire(main, 'dragleave', carried, { relatedTarget: rowIn(MAIN, '/w/p/docs') })
    await settle()
    expect(hints()).toEqual(['Move'])
    fire(main, 'dragleave', carried, { relatedTarget: document.body })
    await settle()
    expect(hints()).toEqual([])
    await shows()
    expect(await over(treeOf(id), carried)).toEqual([])
    await shows()
    fire(rowIn(MAIN, '/w/p/a.txt'), 'dragend', carried)
    await settle()
    expect(hints()).toEqual([])
    const again = drag(MAIN, '/w/p/a.txt')
    expect(await over(main, again)).toEqual(['Move'])
    fire(main, 'drop', again)
    await settle()
    expect(hints()).toEqual([])
  })

  it('nothing for files from the desktop, nor for rows from another window', async () => {
    await two()
    const files = new Carried()
    files.setData('Files', '')
    expect(await over(treeOf(MAIN), files)).toEqual([])
    const rows = fromElsewhere({ machine: 'local', paths: ['/w/z/z.txt'] })
    expect(await over(treeOf(MAIN), rows)).toEqual([])
  })
})
