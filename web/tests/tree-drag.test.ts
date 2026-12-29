// Dragging rows of the files panel's tree onto its folders (PRD-38 C6b): moved, copied with Ctrl,
// the folder a drop goes in, and what the drop takes from what was dragged (V8).
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { setClipboard } from '../src/files/clipboard'
import { hideNotice, noticeState } from '../src/files/notice'
import { resetPasteResults } from '../src/files/pasteResults'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, settle, useFakeCore, wrapper } from './harness'
import {
  Carried,
  dir,
  DRAGGED,
  file,
  fire,
  hello,
  itemOf,
  job,
  LIST,
  openPanel,
  page,
  remote,
  rowOf,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  setClipboard(null)
  resetPasteResults()
})
afterEach(() => {
  closeRightPanel()
  hideNotice()
})

const JOBS = 'POST /api/files/jobs'

/** Drags the row of `from` and drops it on `on` (a row's path, or the tree itself). */
async function dragTo(from: string, on: string | null, keys: { ctrlKey?: boolean } = {}) {
  const carried = new Carried()
  fire(rowOf(from).element, 'dragstart', carried)
  const target = on === null ? wrapper.get('[data-test=tree]').element : rowOf(on).element
  fire(target, 'dragover', carried, keys)
  fire(target, 'drop', carried, keys)
  await settle()
  return carried
}

const P = page('/w/p', [dir('docs'), file('a.txt'), file('b.txt')], { parent: '/w' })

async function local() {
  signedIn()
  answer(LIST('/w/p'), P)
  answer(LIST('/w/p/docs'), page('/w/p/docs', [file('x.txt')], { parent: '/w/p' }))
  answer(JOBS, { status: 200, body: { job: job() } })
  await openPanel()
}

describe('dragging rows (V8)', () => {
  it('rows can be dragged where files can be changed; they carry their machine and paths', async () => {
    await local()
    expect(rowOf('/w/p/a.txt').attributes('draggable')).toBe('true')
    const carried = new Carried()
    fire(rowOf('/w/p/a.txt').element, 'dragstart', carried)
    expect(JSON.parse(carried.getData(DRAGGED))).toEqual({ machine: 'local', paths: ['/w/p/a.txt'] })
    expect(carried.effectAllowed).toBe('copyMove')
    fire(rowOf('/w/p/docs').element, 'dragstart', carried)
    expect(JSON.parse(carried.getData(DRAGGED)).dirs).toEqual(['/w/p/docs'])
  })

  it('not on a Hub that cannot change files', async () => {
    remote({ features: ['files'], remoteVersion: '0.8.2' })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('a.txt')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    expect(rowOf('/r/x/a.txt').attributes('draggable')).toBe(undefined)
  })

  it('dropped on a folder: moved into it; with Ctrl, copied', async () => {
    await local()
    await dragTo('/w/p/a.txt', '/w/p/docs')
    await dragTo('/w/p/b.txt', '/w/p/docs', { ctrlKey: true })
    expect(sent(JOBS)).toEqual([
      { op: 'move', sources: ['/w/p/a.txt'], dest: '/w/p/docs' },
      { op: 'copy', sources: ['/w/p/b.txt'], dest: '/w/p/docs' },
    ])
  })

  it("on a file: into the folder it is in; on the tree's empty space: into the root", async () => {
    await local()
    await itemOf('/w/p/docs').trigger('click')
    await settle()
    await dragTo('/w/p/a.txt', '/w/p/docs/x.txt')
    await dragTo('/w/p/docs/x.txt', '/w/p/b.txt')
    await dragTo('/w/p/docs/x.txt', null)
    expect(sent(JOBS)).toEqual([
      { op: 'move', sources: ['/w/p/a.txt'], dest: '/w/p/docs' },
      { op: 'move', sources: ['/w/p/docs/x.txt'], dest: '/w/p' },
      { op: 'move', sources: ['/w/p/docs/x.txt'], dest: '/w/p' },
    ])
  })

  it('a selected row takes the whole selection; onto its own folder it is sent all the same', async () => {
    await local()
    await itemOf('/w/p/a.txt').trigger('click', { ctrlKey: true })
    await itemOf('/w/p/b.txt').trigger('click', { ctrlKey: true })
    await settle()
    await dragTo('/w/p/b.txt', null)
    expect(sent(JOBS)).toEqual([
      { op: 'move', sources: ['/w/p/a.txt', '/w/p/b.txt'], dest: '/w/p' },
    ])
  })

  it("files from the computer are not this drop's; rows of a machine that cannot send, it says why", async () => {
    await local()
    // Files are the upload's (PRD38-S7), which takes them instead.
    const files = new Carried()
    files.setData('Files', '')
    fire(rowOf('/w/p/docs').element, 'dragover', files)
    fire(rowOf('/w/p/docs').element, 'drop', files)

    const other = new Carried()
    other.setData(DRAGGED, JSON.stringify({ machine: 'm1', paths: ['/r/x/a.txt'] }))
    expect(fire(rowOf('/w/p/docs').element, 'dragover', other).defaultPrevented).toBe(true)
    fire(rowOf('/w/p/docs').element, 'drop', other)
    await settle()
    expect(sent(JOBS)).toEqual([])
    expect(noticeState.notice?.details).toEqual([{ name: 'a.txt', reason: 'm1 is offline.' }])
  })
})
