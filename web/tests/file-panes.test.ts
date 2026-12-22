// Several file lists at once (PRD-43 I3): each has its own place, and they share the folders read,
// the file marked and the selection. The app shows only the main list so far; a second one is put
// in `panes.extra` and drawn beside the app.
import { enableAutoUnmount, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { h } from 'vue'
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
import { trashOpen } from '../src/files/trashView'
import {
  clearSelection,
  selection,
  selectMode,
  setSelection,
  startSelectMode,
} from '../src/files/treeActions'
import { clipboard, setClipboard } from '../src/files/clipboard'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, later, router, setTouchPrimary, settle, useFakeCore, wrapper } from './harness'
import { dir, file, LIST, listed, openPanel, page, remote, sent } from './tree-helpers'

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
const rowIn = (w: VueWrapper, path: string) => w.get(`[data-test=tree-row][data-path="${path}"]`)
const pressIn = async (w: VueWrapper, path: string, keys: { ctrlKey?: boolean } = {}) => {
  await rowIn(w, path).get('[data-test=tree-item]').trigger('click', keys)
  await settle()
}
const pickIn = async (w: VueWrapper, path: string, action: string) => {
  await rowIn(w, path).get('[data-test=tree-menu]').trigger('click')
  await settle()
  await w.get(`[data-test=row-menu] [data-action=${action}]`).trigger('click')
  await settle()
}
const selectedIn = (w: VueWrapper) =>
  w.findAll('[data-test=tree-row][data-selected]').map((r) => r.attributes('data-path'))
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

describe('one selection for all lists (V10)', () => {
  it('selecting in a list takes the selection from the other', async () => {
    const { second } = await two()
    await pressIn(wrapper, '/w/p/a.txt', { ctrlKey: true })
    expect(wrapper.find('[data-test=selection-bar]').exists()).toBe(true)
    expect(second.find('[data-test=selection-bar]').exists()).toBe(false)
    await pressIn(second, '/w/p/docs', { ctrlKey: true })
    expect([selectedIn(wrapper), selectedIn(second)]).toEqual([[], ['/w/p/docs']])
    expect(wrapper.find('[data-test=selection-bar]').exists()).toBe(false)
    expect(second.get('[data-test=selection-count]').text()).toBe('1 selected')
  })

  it("touch's selection mode is only where it was started, and ends with its selection", async () => {
    setTouchPrimary(true)
    const { second } = await two()
    await pickIn(second, '/w/p/a.txt', 'select')
    expect([selectMode('main'), selectMode('p1')]).toEqual([false, true])
    expect(second.findAll('[data-test=tree-check]')).toHaveLength(2)
    expect(wrapper.findAll('[data-test=tree-check]')).toHaveLength(0)
    await pressIn(wrapper, '/w/p/a.txt', { ctrlKey: true })
    expect([selectMode('main'), selectMode('p1')]).toEqual([false, false])
  })

  it('a plain click clears only the selection of its own list', async () => {
    const { second } = await two()
    answer(LIST('/w/p/docs'), page('/w/p/docs', [], { parent: '/w/p' }))
    await pressIn(wrapper, '/w/p/a.txt', { ctrlKey: true })
    await pressIn(second, '/w/p/docs')
    expect(rowIn(second, '/w/p/docs').attributes('aria-expanded')).toBe('true')
    expect(selectedIn(wrapper)).toEqual(['/w/p/a.txt'])
    await pressIn(wrapper, '/w/p/docs')
    expect(selectedIn(wrapper)).toEqual([])
  })

  it('goes with its own list: another root, another machine, or the list gone', async () => {
    remote()
    answer(LIST('/w/p'), P)
    for (const p of ['/w', '/w/p/docs']) answer(LIST(p), page(p, []))
    answer(LIST('~', 0, 'm1'), page('/home/r', []))
    answer(LIST('~'), page('/home/u', []))
    await openPanel()
    const pane = addPane('p1', at('/w/p'))
    await settle()
    const clip = { machine: 'local', op: 'copy' as const, paths: ['/w/p/a.txt'] }
    setClipboard(clip)
    const row = {
      kind: 'entry' as const,
      key: 'local\u0000/w/p/a.txt',
      path: '/w/p/a.txt',
      name: 'a.txt',
      dir: false,
      hidden: false,
      depth: 0,
      expanded: false,
      lock: null,
      inside: undefined,
    }
    const select = async () => {
      setSelection('local', [row], 'p1')
      await settle()
    }
    const left = () => selection('local', 'p1').value.length

    await select()
    setRoot(panes.main, '/w')
    await settle()
    setMachine(panes.main, 'm1')
    await settle()
    toggleExpanded(pane, '/w/p/docs')
    await settle()
    expect(left()).toBe(1)

    setRoot(pane, '/w/p/docs')
    await settle()
    expect(left()).toBe(0)

    await select()
    setMachine(pane, 'm1')
    await settle()
    expect(left()).toBe(0)

    setMachine(pane, 'local')
    await settle()
    startSelectMode('local', [row], 'p1')
    await settle()
    expect(left()).toBe(1)
    panes.extra = []
    await settle()
    expect(left()).toBe(0)
    expect(selectMode('p1')).toBe(false)
    expect(clipboard.value).toBe(clip)
  })
})

describe('a name typed (V11)', () => {
  const fieldIn = (w: VueWrapper) => w.find('[data-test=tree-name-field]')

  it('renaming shows in the list it was asked in, which gets the focus back', async () => {
    const { second } = await two()
    await pickIn(second, '/w/p/a.txt', 'rename')
    expect([fieldIn(wrapper).exists(), fieldIn(second).exists()]).toEqual([false, true])

    answer('POST /api/files/rename', { status: 200, body: { path: '/w/p/b.txt' } })
    answer(LIST('/w/p'), page('/w/p', [dir('docs'), file('b.txt')], { parent: '/w', mtime: 2 }))
    await fieldIn(second).setValue('b.txt')
    await fieldIn(second).trigger('keydown', { key: 'Enter' })
    await settle()
    expect(sent('POST /api/files/rename')).toHaveLength(1)
    expect([namesIn(wrapper), namesIn(second)]).toEqual([
      ['docs', 'b.txt'],
      ['docs', 'b.txt'],
    ])
    expect(document.activeElement).toBe(
      rowIn(second, '/w/p/b.txt').get('[data-test=tree-item]').element,
    )
  })

  it('so does a new folder, which only that list moving closes', async () => {
    const { pane, second } = await two()
    answer(LIST('/w'), page('/w', [dir('p')]))
    await second.get('[data-test=panel-action][data-action=new-folder]').trigger('click')
    await settle()
    expect([fieldIn(wrapper).exists(), fieldIn(second).exists()]).toEqual([false, true])
    setRoot(panes.main, '/w')
    await settle()
    expect(fieldIn(second).exists()).toBe(true)

    answer(LIST('/w/p/docs'), page('/w/p/docs', [], { parent: '/w/p' }))
    await pickIn(second, '/w/p/docs', 'new-folder-here')
    expect(pane.location?.expanded).toEqual(['/w/p/docs'])
    expect(panes.main.location?.expanded).toEqual([])
    expect(fieldIn(second).exists()).toBe(true)
    setRoot(pane, '/w')
    await settle()
    expect(fieldIn(second).exists()).toBe(false)
  })
})

describe('Recently deleted (V12)', () => {
  it('opens in the list it was picked in, and closes as that list moves', async () => {
    const { pane, second } = await two()
    answer(LIST('/w'), page('/w', [dir('p')]))
    answer('GET /api/files/trash', { status: 200, body: { items: [] } })
    await second.get('[data-test=panel-places]').trigger('click')
    await settle()
    await second.get('[data-test=place-trash]').trigger('click')
    await settle()
    expect([trashOpen('main'), trashOpen('p1')]).toEqual([false, true])
    expect(second.find('[data-test=trash]').exists()).toBe(true)
    expect(wrapper.find('[data-test=trash]').exists()).toBe(false)
    expect(treeOf(wrapper).style.display).toBe('')
    expect(treeOf(second).style.display).toBe('none')

    setRoot(panes.main, '/w')
    await settle()
    expect(trashOpen('p1')).toBe(true)
    setRoot(pane, '/w')
    await settle()
    expect(trashOpen('p1')).toBe(false)
    expect(treeOf(second).style.display).toBe('')
  })
})

describe('ids in the page (V18)', () => {
  it('are of one element each, and labels are of their own list', async () => {
    remote()
    answer(LIST('/w/p'), P)
    await openPanel()
    const pane = addPane('p1', at('/w/p'))
    await settle()
    wrapper.unmount()
    // Both in one app, as they will be: `useId` tells apart only what is in the same app.
    const both = mount(
      { render: () => [panes.main, pane].map((p) => h(FilePanel, { pane: p, key: p.id })) },
      { global: { plugins: [router] }, attachTo: document.body },
    )
    await settle()
    const ids = [...document.querySelectorAll('[id]')].map((el) => el.id)
    expect(ids.length).toBeGreaterThan(0)
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([])
    const lists = both.findAll('[data-test=file-panel]')
    expect(lists).toHaveLength(2)
    for (const list of lists) {
      const named = [
        ...list.findAll('label[for]').map((l) => l.attributes('for')!),
        ...list
          .findAll('[aria-labelledby]')
          .flatMap((el) => el.attributes('aria-labelledby')!.split(' ')),
      ]
      expect(named.length).toBeGreaterThan(2)
      for (const id of named) {
        const el = document.getElementById(id)
        expect(el && list.element.contains(el), id).toBe(true)
      }
    }
  })
})

describe('actions know their list (V13)', () => {
  it('Set as root in the second list leaves the main one', async () => {
    const { pane, second } = await two()
    answer(LIST('/w/p/docs'), page('/w/p/docs', [], { parent: '/w/p' }))
    await pickIn(second, '/w/p/docs', 'set-root')
    expect(pane.location).toEqual(at('/w/p/docs'))
    expect(panes.main.location).toEqual(at('/w/p'))
  })
})
