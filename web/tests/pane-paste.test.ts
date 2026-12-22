// Paste at the top of each file list (PRD-43): into that list's root what was cut or copied in any
// of them, when it is there and can be pressed, and where the focus goes once it is gone.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { clipboard, setClipboard } from '../src/files/clipboard'
import { addPane } from '../src/files/extraPanes'
import type { Job } from '../src/files/jobs'
import { hideNotice } from '../src/files/notice'
import { MAIN, panes } from '../src/files/panes'
import { resetPasteResults } from '../src/files/pasteResults'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { give, useAnyCore } from './any-core'
import {
  answer,
  error,
  lastSocket,
  later,
  sessionOf,
  setScreenWidth,
  settle,
  useFakeCore,
  wrapper,
} from './harness'
import {
  byTest,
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

function setWidth(px: number) {
  setScreenWidth(px)
  Object.defineProperty(window, 'innerWidth', { value: px, configurable: true })
  window.dispatchEvent(new Event('resize'))
}

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  setClipboard(null)
  resetPasteResults()
})
afterEach(() => {
  panes.extra = []
  setClipboard(null)
  closeRightPanel()
  hideNotice()
  setWidth(1024)
})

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
const started = { status: 200, body: { job } }

const box: MachineView = { ...m1, features: ['files', 'files-manage', 'files-transfer'] }

/** The main list at `/w/p` here, and one added at `path` of machine `m`; the added one's id. */
async function two(
  path = '/w/q',
  m = 'local',
  over: { box?: Partial<MachineView>; sessions?: Session[] } = {},
) {
  signedIn(over.sessions ?? [S1], [{ ...box, ...over.box }])
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  answer(JOBS, started)
  give(LIST('/w/p'), page('/w/p', [dir('docs'), file('a.txt'), file('b.txt')], { parent: '/w' }))
  give(LIST('/w/q'), page('/w/q', [dir('sub'), file('q.txt')], { parent: '/w' }))
  await openPanel()
  await hello()
  const id = addPane({ machine: m, path })
  await settle()
  return id
}

const pasteIn = (id: string) => listOf(id).find('[data-action=paste-root]')
const button = (id: string) => pasteIn(id).element as HTMLButtonElement
const treeOf = (id: string) => listOf(id).get('[data-test=tree]').element as HTMLElement
const rowIn = (id: string, path: string) =>
  listOf(id).get(`[data-test=tree-row][data-path="${path}"]`)

async function pick(id: string, path: string, action: 'copy' | 'cut') {
  await rowIn(id, path).get('[data-test=tree-menu]').trigger('click')
  await settle()
  await listOf(id).get(`[data-test=row-menu] [data-action=${action}]`).trigger('click')
  await settle()
}

/** Presses list `id`'s Paste as a mouse does: the focus goes on it. */
async function paste(id: string) {
  button(id).focus()
  await pasteIn(id).trigger('click')
  await settle()
}

async function scrollTree(id: string, top: number) {
  treeOf(id).scrollTop = top
  treeOf(id).dispatchEvent(new Event('scroll'))
  await settle()
}

describe('when it is there (V1)', () => {
  it.each(['copy', 'cut'] as const)('in every list after %s, until Escape', async (action) => {
    const id = await two()
    expect([MAIN, id].map((p) => pasteIn(p).exists())).toEqual([false, false])
    await pick(MAIN, '/w/p/a.txt', action)
    expect(wrapper.findAll('[data-action=paste-root]')).toHaveLength(2)
    for (const p of [MAIN, id]) {
      expect(pasteIn(p).attributes('aria-label')).toBe('Paste')
      expect(pasteIn(p).find('svg').exists()).toBe(true)
    }
    await rowIn(MAIN, '/w/p/a.txt').get('[data-test=tree-item]').trigger('keydown', {
      key: 'Escape',
    })
    await settle()
    expect(wrapper.findAll('[data-action=paste-root]')).toHaveLength(0)
  })
})

describe('on the same machine (V2)', () => {
  it('moves what was cut into the root of its list, once', async () => {
    const id = await two()
    await pick(MAIN, '/w/p/a.txt', 'cut')
    expect(rowIn(MAIN, '/w/p/a.txt').attributes('data-cut')).toBe('true')
    await paste(id)
    expect(sent(JOBS)).toEqual([{ op: 'move', sources: ['/w/p/a.txt'], dest: '/w/q' }])
    expect(wrapper.findAll('[data-action=paste-root]')).toHaveLength(0)
    expect(rowIn(MAIN, '/w/p/a.txt').attributes('data-cut')).toBe(undefined)
  })

  it('copies what was copied, as often as pressed', async () => {
    const id = await two()
    await pick(MAIN, '/w/p/a.txt', 'copy')
    await paste(id)
    await paste(id)
    const copy = { op: 'copy', sources: ['/w/p/a.txt'], dest: '/w/q' }
    expect(sent(JOBS)).toEqual([copy, copy])
    expect(pasteIn(id).exists()).toBe(true)
  })

  it('pressed again before it started, what was cut is moved once', async () => {
    const id = await two()
    const slow = later()
    answer(JOBS, slow.reply)
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await paste(id)
    await paste(id)
    slow.give(started)
    await settle()
    expect(sent(JOBS)).toHaveLength(1)
  })
})

describe('on another machine (V3)', () => {
  it('plans a move to its root', async () => {
    const id = await two('/r', 'm1')
    answer(PLAN, 'pending')
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await paste(id)
    expect(sent(PLAN)).toEqual([
      { op: 'move', from: 'local', to: 'm1', dest: '/r', paths: ['/w/p/a.txt'], final: true },
    ])
  })
})

describe('when it cannot be pressed (V4)', () => {
  const clip = { machine: 'local', op: 'copy' as const, paths: ['/w/p/a.txt'] }
  /** Whether Paste and Upload of list `id` are disabled. */
  const disabled = (id: string) =>
    ['paste-root', 'upload'].map(
      (a) => (listOf(id).get(`[data-action=${a}]`).element as HTMLButtonElement).disabled,
    )

  it('its root takes nothing', async () => {
    give(LIST('/w/hub'), page('/w/hub', [], { parent: '/w', lock: 'inside' }))
    const id = await two('/w/hub')
    setClipboard(clip)
    await settle()
    expect(disabled(id)).toEqual([true, true])
    expect(disabled(MAIN)).toEqual([false, false])
  })

  it('its root is not read yet', async () => {
    const slow = later()
    give(LIST('/w/slow'), slow.reply)
    const id = await two('/w/slow')
    setClipboard(clip)
    await settle()
    expect(disabled(id)).toEqual([true, true])
    slow.give(page('/w/slow', [], { parent: '/w' }))
    await settle()
    expect(disabled(id)).toEqual([false, false])
  })

  it('its machine is offline', async () => {
    const id = await two('/r', 'm1')
    setClipboard(clip)
    await settle()
    expect(disabled(id)).toEqual([false, false])
    lastSocket().serverSend({
      machine: 'local',
      seq: 9,
      type: 'machine.state',
      session: null,
      data: { id: 'm1', state: 'offline' },
    })
    await settle()
    expect(disabled(id)).toEqual([true, true])
  })

  it('its machine runs an older Hub', async () => {
    const id = await two('/r', 'm1', { box: { features: ['files'] } })
    setClipboard(clip)
    await settle()
    expect(disabled(id)).toEqual([true, true])
  })
})

describe('not started (V5)', () => {
  it('refused by the core: it stays to press again, with the focus', async () => {
    const id = await two()
    answer(JOBS, error(400, 'BAD_DEST', 'Not there.'))
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await paste(id)
    expect(byTest('file-notice').exists()).toBe(true)
    expect(clipboard.value?.paths).toEqual(['/w/p/a.txt'])
    expect(document.activeElement).toBe(button(id))
    answer(JOBS, started)
    await paste(id)
    expect(sent(JOBS)).toHaveLength(2)
    expect(pasteIn(id).exists()).toBe(false)
  })

  it('the question called off: the same', async () => {
    const id = await two('/w/q', 'local', {
      sessions: [S1, sessionOf('S2', { title: 'Docs', cwd: '/w/p/docs' })],
    })
    await pick(MAIN, '/w/p/docs', 'cut')
    await paste(id)
    const cancel = [...document.querySelectorAll<HTMLElement>('dialog[open] button')].find(
      (b) => b.textContent?.trim() === 'Cancel',
    )
    cancel!.click()
    await settle()
    expect(sent(JOBS)).toEqual([])
    expect(clipboard.value?.paths).toEqual(['/w/p/docs'])
    expect(document.activeElement).toBe(button(id))
  })
})

describe('the focus once it is gone (V6)', () => {
  const MANY = Array.from({ length: 200 }, (_, i) => file(`f${i}`))

  it("goes to the row the keys are on in its list's tree", async () => {
    const id = await two()
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await paste(id)
    expect(document.activeElement).toBe(rowIn(id, '/w/q/sub').get('[tabindex="0"]').element)
    expect(document.activeElement?.getAttribute('data-test')).toBe('tree-item')
    expect(treeOf(id).scrollTop).toBe(0)
  })

  it('goes to the tree when that row is not drawn, and nothing scrolls', async () => {
    give(LIST('/w/many'), page('/w/many', MANY, { parent: '/w' }))
    const id = await two('/w/many')
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await scrollTree(id, 2800)
    await paste(id)
    expect(document.activeElement).toBe(treeOf(id))
    expect(treeOf(id).scrollTop).toBe(2800)
    // The progress comes at the bottom: the tree is shorter, the row still out of view.
    Object.defineProperty(treeOf(id), 'clientHeight', { value: 300, configurable: true })
    window.dispatchEvent(new Event('resize'))
    await settle()
    expect(treeOf(id).scrollTop).toBe(2800)
  })

  it('leaves alone a focus taken elsewhere meanwhile', async () => {
    const id = await two()
    const slow = later()
    answer(JOBS, slow.reply)
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await paste(id)
    const item = rowIn(MAIN, '/w/p/b.txt').get('[data-test=tree-item]').element as HTMLElement
    item.focus()
    slow.give(started)
    await settle()
    expect(pasteIn(id).exists()).toBe(false)
    expect(document.activeElement).toBe(item)
  })

  it('a line more at the top, for Paste, does not scroll the tree; a bar at the bottom does', async () => {
    give(LIST('/w/many'), page('/w/many', MANY, { parent: '/w' }))
    const id = await two('/w/many')
    const tree = treeOf(id)
    const lay = (top: number, height: number) => {
      tree.getBoundingClientRect = () => new DOMRect(0, top, 280, height)
      Object.defineProperty(tree, 'clientHeight', { value: height, configurable: true })
      window.dispatchEvent(new Event('resize'))
    }
    lay(80, 560)
    // The last row wholly in view.
    ;(rowIn(id, '/w/many/f19').get('[data-test=tree-item]').element as HTMLElement).focus()
    await rowIn(id, '/w/many/f19').get('[data-test=tree-item]').trigger('click', { ctrlKey: true })
    lay(118, 522)
    expect(tree.scrollTop).toBe(0)
    lay(80, 560)
    lay(80, 520)
    expect(tree.scrollTop).toBe(40)

    // One in view only in part comes into view too.
    await scrollTree(id, 0)
    lay(80, 550)
    lay(80, 520)
    expect(tree.scrollTop).toBe(40)
  })
})

describe('on a phone (V7)', () => {
  it('cut in Main, pasted from the top of another tab', async () => {
    setWidth(375)
    const id = await two()
    const go = async (p: string) => {
      await wrapper.get(`[data-test=pane-tab][data-pane="${p}"]`).trigger('click')
      await settle()
    }
    await go(MAIN)
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await go(id)
    await paste(id)
    expect(sent(JOBS)).toEqual([{ op: 'move', sources: ['/w/p/a.txt'], dest: '/w/q' }])
  })
})

describe('the selection (V8)', () => {
  it('made in another list, what was cut is still what is pasted', async () => {
    const id = await two()
    await pick(MAIN, '/w/p/a.txt', 'cut')
    await rowIn(id, '/w/q/q.txt').get('[data-test=tree-item]').trigger('click', { ctrlKey: true })
    await settle()
    expect(rowIn(id, '/w/q/q.txt').attributes('data-selected')).toBe('true')
    await paste(id)
    expect(sent(JOBS)).toEqual([{ op: 'move', sources: ['/w/p/a.txt'], dest: '/w/q' }])
  })
})
