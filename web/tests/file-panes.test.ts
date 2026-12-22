// Several file lists at once (PRD-43 I3): each has its own place, and they share the folders read,
// the file marked and the selection. The app shows only the main list so far; a second one is put
// in `panes.extra` and drawn beside the app.
import { enableAutoUnmount, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import FilePanel from '../src/components/files/FilePanel.vue'
import { PANEL_KEY, type PanelLocation } from '../src/files/panel'
import {
  allPanes,
  goUp,
  type Pane,
  panelState,
  panes,
  retargetRoots,
  reveal,
  setMachine,
  setRoot,
  toggleExpanded,
  usePane,
} from '../src/files/panes'
import { folderOf, refreshFolder, resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, later, router, settle, useFakeCore, wrapper } from './harness'
import { dir, file, LIST, listed, openPanel, page, remote } from './tree-helpers'

useFakeCore()
enableAutoUnmount(afterEach)

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
})
afterEach(() => {
  panes.extra = []
  closeRightPanel()
  vi.restoreAllMocks()
})

const at = (root: string, expanded: string[] = [], machine = 'local'): PanelLocation => ({
  machine,
  root,
  expanded,
})

function addPane(id: string, location: PanelLocation): Pane {
  panes.extra.push({ id, location, scrollTop: 0, moves: 0 })
  return panes.extra.at(-1)!
}

/** The list `pane`, drawn beside the app. */
async function draw(pane: Pane): Promise<VueWrapper> {
  const w = mount(FilePanel, {
    props: { pane },
    global: { plugins: [router] },
    attachTo: document.body,
  })
  await settle()
  return w
}

const treeOf = (w: VueWrapper) => w.get('[data-test=tree]').element as HTMLElement
const namesIn = (w: VueWrapper) => w.findAll('[data-test=tree-name]').map((n) => n.text())
const markedIn = (w: VueWrapper) =>
  w.findAll('[data-test=tree-row][data-revealed]').map((r) => r.attributes('data-path'))

const P = page('/w/p', [dir('docs'), file('a.txt')], { parent: '/w' })

/** The main list at `/w/p`, and a second one `p1` drawn at `location`. */
async function two(location = at('/w/p')) {
  remote()
  answer(LIST('/w/p'), P)
  await openPanel()
  const pane = addPane('p1', location)
  const second = await draw(pane)
  return { pane, second }
}

describe('the folders read are shared', () => {
  it('a folder two lists show is read once, and both show what came (V4)', async () => {
    const { second } = await two()
    expect(listed(LIST('/w/p'))).toBe(1)
    expect(namesIn(second)).toEqual(['docs', 'a.txt'])
    answer(LIST('/w/p'), page('/w/p', [file('new.txt')], { parent: '/w', mtime: 2 }))
    void refreshFolder('local', '/w/p')
    void refreshFolder('local', '/w/p')
    await settle()
    expect(listed(LIST('/w/p'))).toBe(2)
    expect(namesIn(wrapper)).toEqual(['new.txt'])
    expect(namesIn(second)).toEqual(['new.txt'])
  })

  it('two lists at the home folder read it once, and both take its path', async () => {
    remote()
    answer(LIST('/w/p'), P)
    answer(LIST('~'), page('/home/u', [file('h.txt')]))
    await openPanel()
    const one = addPane('p1', at('~'))
    const other = addPane('p2', at('~'))
    await settle()
    expect(listed(LIST('~'))).toBe(1)
    expect([one.location?.root, other.location?.root]).toEqual(['/home/u', '/home/u'])
    expect([one.moves, other.moves]).toEqual([0, 0])
  })
})

describe('each list has its own place (V5)', () => {
  it('moving another one leaves the main one, and what is kept for its conversation', async () => {
    remote()
    answer(LIST('/w/p'), P)
    for (const p of ['/w/p/docs', '/w']) answer(LIST(p), page(p, []))
    answer(LIST('~', 0, 'm1'), page('/home/r', []))
    await openPanel()
    const pane = addPane('p1', at('/w/p'))
    await settle()
    const main = JSON.stringify(panes.main)
    const kept = sessionStorage.getItem(PANEL_KEY)
    expect(kept).toContain('/w/p')

    toggleExpanded(pane, '/w/p/docs')
    expect(pane.location).toEqual(at('/w/p', ['/w/p/docs']))
    setRoot(pane, '/w/p/docs')
    expect(pane.location).toEqual(at('/w/p/docs'))
    goUp(pane, '/w')
    expect(pane.location).toEqual(at('/w', ['/w/p/docs']))
    setMachine(pane, 'm1')
    expect(pane.location).toEqual(at('~', [], 'm1'))
    expect(pane.moves).toBe(4)
    await settle()
    // Read as the machine spells it: not a move.
    expect(pane.location).toEqual(at('/home/r', [], 'm1'))
    expect(pane.moves).toBe(4)

    expect(JSON.stringify(panes.main)).toBe(main)
    expect(sessionStorage.getItem(PANEL_KEY)).toBe(kept)
  })
})

describe('the lists (V6)', () => {
  it('come with the main one first, then the others in their order', () => {
    addPane('p2', at('/b'))
    addPane('p1', at('/a'))
    expect(allPanes().map((p) => p.id)).toEqual(['main', 'p2', 'p1'])
  })

  it('what is in a list is about that list', async () => {
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('r.txt')], { parent: '/r' }))
    const { second } = await two(at('/r/x', [], 'm1'))
    const path = (w: VueWrapper) => (w.get('[data-test=panel-path]').element as HTMLInputElement).value
    expect([path(wrapper), path(second)]).toEqual(['/w/p', '/r/x'])
    expect([namesIn(wrapper), namesIn(second)]).toEqual([['docs', 'a.txt'], ['r.txt']])
    expect(second.get('[data-test=panel-machine] button').text()).toBe('B')
  })

  it('outside any, `usePane` throws', () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    expect(() => mount({ setup: () => (usePane(), () => null) })).toThrow('not inside a file list')
  })
})

describe('marking a file (V7, V8)', () => {
  const MANY = Array.from({ length: 200 }, (_, i) => file(`f${i}`))

  async function big() {
    remote()
    answer(LIST('/w/p'), page('/w/p', MANY, { parent: '/w' }))
    await openPanel()
    const second = await draw(addPane('p1', at('/w/p')))
    return { second }
  }
  const tops = (second: VueWrapper) => [treeOf(wrapper).scrollTop > 0, treeOf(second).scrollTop > 0]

  it('every list marks it; only the main one scrolls unless another is named', async () => {
    const { second } = await big()
    reveal('local', '/w/p/f150')
    await settle()
    expect(tops(second)).toEqual([true, false])
    expect(markedIn(wrapper)).toEqual(['/w/p/f150'])
    // Marked in the second one too, drawn once scrolled there.
    treeOf(second).scrollTop = treeOf(wrapper).scrollTop
    await second.get('[data-test=tree]').trigger('scroll')
    expect(markedIn(second)).toEqual(['/w/p/f150'])
    expect(panes.extra[0]!.scrollTop).toBe(treeOf(second).scrollTop)
  })

  it('the list named scrolls alone, each time it is asked', async () => {
    const { second } = await big()
    reveal('local', '/w/p/f150', 'p1')
    await settle()
    expect(tops(second)).toEqual([false, true])
    treeOf(second).scrollTop = 0
    await second.get('[data-test=tree]').trigger('scroll')
    // The file's tab marks it once more: nothing new was asked.
    reveal('local', '/w/p/f150')
    await settle()
    expect(tops(second)).toEqual([false, false])
    reveal('local', '/w/p/f150', 'p1')
    await settle()
    expect(tops(second)).toEqual([false, true])
  })

  it('a folder that comes late is scrolled to then', async () => {
    remote()
    answer(LIST('/w/p'), P)
    const slow = later()
    answer(LIST('/w/p/docs'), slow.reply)
    await openPanel()
    const pane = addPane('p1', at('/w/p'))
    const second = await draw(pane)
    toggleExpanded(pane, '/w/p/docs')
    toggleExpanded(panes.main, '/w/p/docs')
    reveal('local', '/w/p/docs/f150', 'p1')
    reveal('local', '/w/p/docs/f150')
    await settle()
    expect(tops(second)).toEqual([false, false])
    slow.give(page('/w/p/docs', MANY, { parent: '/w/p' }))
    await settle()
    expect(tops(second)).toEqual([false, true])
  })

  it('the same file marked again keeps the list named; another file does not', () => {
    reveal('local', '/w/p/a', 'p1')
    reveal('local', '/w/p/a/')
    expect(panelState.revealed?.scrollIn).toBe('p1')
    reveal('local', '/w/p/b')
    expect(panelState.revealed).toEqual({ machine: 'local', path: '/w/p/b' })
    reveal('local', '/w/p/b', 'p1')
    reveal('m1', '/w/p/b')
    expect(panelState.revealed).toEqual({ machine: 'm1', path: '/w/p/b' })
  })
})

describe('a folder renamed (V9)', () => {
  it('moves the places of every list with it, which is no move', async () => {
    remote()
    answer(LIST('/w/p'), P)
    answer(LIST('/w/p/docs'), page('/w/p/docs', [dir('in')], { parent: '/w/p' }))
    answer(LIST('/w/p/docs/in'), page('/w/p/docs/in', [file('x')], { parent: '/w/p/docs' }))
    await openPanel()
    const pane = addPane('p1', at('/w/p/docs', ['/w/p/docs/in']))
    const elsewhere = addPane('p2', at('/w/p/docs', [], 'm1'))
    toggleExpanded(panes.main, '/w/p/docs')
    await draw(pane)
    reveal('local', '/w/p/docs/in/x', 'p1')
    await settle()
    const moves = allPanes().map((p) => p.moves)

    retargetRoots('local', '/w/p/docs', '/w/p/notes')
    expect(panes.main.location).toEqual(at('/w/p', ['/w/p/notes']))
    expect(pane.location).toEqual(at('/w/p/notes', ['/w/p/notes/in']))
    expect(elsewhere.location).toEqual(at('/w/p/docs', [], 'm1'))
    expect(panelState.revealed).toEqual({
      machine: 'local',
      path: '/w/p/notes/in/x',
      scrollIn: 'p1',
    })
    expect(folderOf('local', '/w/p/docs')).toBe(undefined)
    expect(folderOf('local', '/w/p/notes/in')).toMatchObject({ path: '/w/p/notes/in' })
    expect(sessionStorage.getItem(PANEL_KEY)).toContain('/w/p/notes')
    expect(sessionStorage.getItem(PANEL_KEY)).not.toContain('/w/p/docs')
    expect(allPanes().map((p) => p.moves)).toEqual(moves)
  })
})
