// Files and folders dropped from the desktop on the tree (PRD-38 S7 V9): what is listed of them,
// empty folders made, and which folder takes them.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetConflicts } from '../src/files/conflicts'
import { hideNotice } from '../src/files/notice'
import { panes, toggleExpanded } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { resetUploads } from '../src/files/uploads'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, FakeXhr, settle, useFakeCore, wrapper } from './harness'
import { dir, file, LIST, openPanel, page, rowOf, sent, signedIn } from './tree-helpers'

useFakeCore()

beforeEach(() => {
  vi.stubGlobal('XMLHttpRequest', FakeXhr)
  resetRightPanel()
  resetTree()
  clearSelection()
  resetConflicts()
  resetUploads()
  hideNotice()
})
afterEach(() => {
  vi.unstubAllGlobals()
  closeRightPanel()
})

const D = '/w/p'
const PLAN = 'POST /api/files/upload/plan'

/** Answers after a turn, as the browser does. */
const later = <T>(ok: (v: T) => void, v: T) => void Promise.resolve().then(() => ok(v))

const fileEntry = (name: string, content = 'x') => ({
  name,
  isFile: true,
  isDirectory: false,
  file: (ok: (f: File) => void) => later(ok, new File([content], name)),
})

/** A folder whose reader gives one child at a time. */
const dirEntry = (name: string, children: unknown[]) => ({
  name,
  isFile: false,
  isDirectory: true,
  createReader: () => {
    let at = 0
    return {
      readEntries: (ok: (part: unknown[]) => void) => {
        const part = children.slice(at, at + 1)
        at += part.length
        later(ok, part)
      },
    }
  },
})

const DROPPED = [
  fileEntry('a.txt', 'abc'),
  dirEntry('pics', [fileEntry('x.png', 'xy'), dirEntry('empty', [])]),
]

/**
 * Drops `entries` from the desktop on `el`. As in a browser, the items are there only while the
 * drop is handled.
 */
function drop(el: Element, entries: unknown[], over: { types?: string[]; noEntries?: true } = {}) {
  let live = true
  const items = entries.map((entry) => ({
    kind: 'file',
    getAsFile: () => null,
    ...(over.noEntries ? {} : { webkitGetAsEntry: () => (live ? entry : null) }),
  }))
  const files = entries.map((e) => new File(['abc'], (e as { name: string }).name))
  const e = new Event('drop', { bubbles: true, cancelable: true })
  Object.defineProperty(e, 'dataTransfer', {
    value: {
      types: over.types ?? ['Files'],
      get items() {
        return live ? items : []
      },
      get files() {
        return live ? files : []
      },
    },
  })
  el.dispatchEvent(e)
  live = false
  return e
}

async function tree() {
  signedIn()
  answer(
    LIST(D),
    page(D, [dir('docs'), dir('hub', { lock: 'hub', inside: true }), file('top.txt')], {
      parent: '/w',
    }),
  )
  answer(LIST('/w/p/docs'), page('/w/p/docs', [file('in.txt')], { parent: D }))
  answer(PLAN, { status: 200, body: { items: [], conflicts: [] } })
  await openPanel()
}

const dests = () => sent(PLAN).map((b: { dest: string }) => b.dest)

describe('dropped from the desktop (V9)', () => {
  it('files and folders are listed with their paths, empty folders too, and sent', async () => {
    await tree()
    answer(PLAN, {
      status: 200,
      body: {
        items: ['a.txt', 'pics/x.png', 'pics/empty'].map((rel) => ({
          rel,
          target: rel,
          renamed: false,
        })),
        conflicts: [],
      },
    })
    const e = drop(rowOf('/w/p/docs').element, DROPPED)
    expect(e.defaultPrevented).toBe(true)
    await settle()
    expect(sent(PLAN)).toEqual([
      {
        dest: '/w/p/docs',
        items: [
          { rel: 'a.txt', kind: 'file', size: 3 },
          { rel: 'pics/x.png', kind: 'file', size: 2 },
          { rel: 'pics/empty', kind: 'dir', size: 0 },
        ],
      },
    ])
    FakeXhr.last().respond(200, { path: '/w/p/docs/a.txt' })
    await settle()
    FakeXhr.last().respond(200, { path: '/w/p/docs/pics/x.png' })
    await settle()
    const made = FakeXhr.last()
    const q = new URL(made.url, 'http://h').searchParams
    expect(q.get('path')).toBe('/w/p/docs/pics/empty')
    expect(q.get('dir')).toBe('1')
    expect(made.body).toBeNull()
  })

  it('on a file: the folder it is in; on empty space: the root', async () => {
    await tree()
    toggleExpanded(panes.main, '/w/p/docs')
    await settle()
    for (const el of [
      rowOf('/w/p/top.txt').element,
      rowOf('/w/p/docs/in.txt').element,
      wrapper.get('[data-test=tree]').element,
    ]) {
      drop(el, [fileEntry('a.txt')])
      await settle()
      // Done, so the next is planned (one batch at a time).
      FakeXhr.last().respond(200, { path: '/w/p/a.txt' })
      await settle()
    }
    expect(dests()).toEqual([D, '/w/p/docs', D])
  })

  it('a folder that takes nothing does not take it', async () => {
    await tree()
    const e = drop(rowOf('/w/p/hub').element, [fileEntry('a.txt')])
    await settle()
    expect(e.defaultPrevented).toBe(false)
    expect(sent(PLAN)).toEqual([])
  })

  it('what carries no files is not an upload', async () => {
    await tree()
    const e = drop(rowOf('/w/p/docs').element, [fileEntry('a.txt')], { types: ['text/plain'] })
    await settle()
    expect(e.defaultPrevented).toBe(false)
    expect(sent(PLAN)).toEqual([])
  })

  it('a browser without entries: the files dropped', async () => {
    await tree()
    drop(rowOf('/w/p/docs').element, [fileEntry('a.txt')], { noEntries: true })
    await settle()
    expect(sent(PLAN)).toEqual([
      { dest: '/w/p/docs', items: [{ rel: 'a.txt', kind: 'file', size: 3 }] },
    ])
  })
})
