// The tree's extension point (PRD-38 I19, V1): actions registered by order, where each is offered,
// what `run` is given, and dragging rows and dropping on folders.
import { mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ref } from 'vue'
import FilePanel from '../src/components/files/FilePanel.vue'
import { panes } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import {
  clearSelection,
  contextOf,
  menuActionsFor,
  onDropOnFolder,
  onRowDrag,
  registerRowAction,
  registeredRowActions,
  registerTopAction,
  setSelection,
  type EntryRow,
  type RowAction,
} from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, router, settle, useFakeCore, wrapper } from './harness'
import {
  dir,
  file,
  itemOf,
  LIST,
  openMenu,
  openPanel,
  page,
  pick,
  remote,
  rowOf,
  signedIn,
} from './tree-helpers'

useFakeCore()

const undo: (() => void)[] = []
beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
})
afterEach(() => {
  for (const u of undo.splice(0)) u()
  closeRightPanel()
})

const add = (a: RowAction) => undo.push(registerRowAction(a))
const fake = (id: string, order: number, over: Partial<RowAction> = {}): RowAction => ({
  id,
  label: () => id,
  order,
  mutates: false,
  when: () => true,
  run: () => {},
  ...over,
})

const row = (path: string, over: Partial<EntryRow> = {}): EntryRow => ({
  kind: 'entry',
  key: `local\u0000${path}`,
  path,
  name: path.split('/').at(-1)!,
  dir: false,
  hidden: false,
  depth: 0,
  expanded: false,
  lock: null,
  inside: undefined,
  ...over,
})

describe('registering actions (V1)', () => {
  it('orders them by `order`, whoever registered first', () => {
    add(fake('fake-download', 50))
    add(fake('fake-rename', 10))
    add(fake('fake-25', 25))
    const mine = registeredRowActions()
      .map((a) => a.id)
      .filter((id) => id.startsWith('fake-'))
    expect(mine).toEqual(['fake-rename', 'fake-25', 'fake-download'])
  })

  it('one registered again under its id replaces it; taking it away removes it', () => {
    add(fake('fake-a', 25, { label: () => 'first' }))
    const remove = registerRowAction(fake('fake-a', 26, { label: () => 'second' }))
    const ours = () => registeredRowActions().filter((a) => a.id === 'fake-a')
    expect(ours().map((a) => a.label())).toEqual(['second'])
    remove()
    expect(ours()).toEqual([])
  })

  it('offers an action only where `when` says, and a changing one only where it may change', () => {
    add(fake('fake-dirs', 25, { when: (r) => r.dir }))
    add(fake('fake-change', 26, { mutates: true }))
    const ctx = contextOf('local', 'menu', 'main')
    const ids = (r: EntryRow) =>
      menuActionsFor([r], ctx)
        .map((a) => a.id)
        .filter((id) => id.startsWith('fake-'))
    expect(ids(row('/a'))).toEqual(['fake-change'])
    expect(ids(row('/d', { dir: true }))).toEqual(['fake-dirs', 'fake-change'])
    expect(ids(row('/d', { dir: true, lock: 'hub' }))).toEqual(['fake-dirs'])
  })

  it('several rows: only actions on the bar, offered on every one of them', () => {
    add(fake('fake-bar', 25, { bar: true }))
    add(fake('fake-menu', 26))
    add(fake('fake-files', 27, { bar: true, when: (r) => !r.dir }))
    const ctx = contextOf('local', 'bar', 'main')
    const ids = (rs: EntryRow[]) =>
      menuActionsFor(rs, ctx)
        .map((a) => a.id)
        .filter((id) => id.startsWith('fake-'))
    expect(ids([row('/a'), row('/b')])).toEqual(['fake-bar', 'fake-files'])
    expect(ids([row('/a'), row('/d', { dir: true })])).toEqual(['fake-bar'])
  })

  it('a folder takes items as its entry says; the root as its page says', () => {
    const ctx = contextOf('local', 'menu', 'main')
    expect(ctx.canPutInto(row('/d', { dir: true, inside: false, lock: 'hub' }))).toBe(true)
    expect(ctx.canPutInto(row('/d', { dir: true, inside: true, lock: 'hub' }))).toBe(false)
    // An older remote Hub does not say.
    expect(ctx.canPutInto(row('/d', { dir: true, inside: undefined }))).toBe(true)
  })
})

describe('dragging and dropping (V1)', () => {
  async function tree(lock: 'inside' | null = null) {
    signedIn()
    answer(
      LIST('/w/p'),
      page(
        '/w/p',
        [dir('d'), dir('h', { lock: 'hub', inside: true }), file('a.txt'), file('b.txt')],
        { parent: '/w', lock },
      ),
    )
    await openPanel()
  }

  const drag = (el: Element, type: string) => {
    const e = new Event(type, { bubbles: true, cancelable: true })
    el.dispatchEvent(e)
    return e
  }

  it('a handler that accepts lets a folder take the drop, and gets that folder', async () => {
    await tree()
    const drop = vi.fn()
    undo.push(onDropOnFolder({ accepts: () => true, drop }))
    const d = rowOf('/w/p/d').element
    expect(drag(d, 'dragover').defaultPrevented).toBe(true)
    await settle()
    expect(rowOf('/w/p/d').attributes('data-drop')).toBe('true')
    drag(d, 'drop')
    expect(drop).toHaveBeenCalledWith({ machine: 'local', folder: '/w/p/d' }, expect.anything())
    // A file's row: the folder it is in, here the root.
    drag(rowOf('/w/p/a.txt').element, 'drop')
    expect(drop).toHaveBeenLastCalledWith({ machine: 'local', folder: '/w/p' }, expect.anything())
  })

  it('nothing accepting, or a folder that takes nothing, does not take the drop', async () => {
    await tree()
    const drop = vi.fn()
    undo.push(onDropOnFolder({ accepts: () => false, drop }))
    expect(drag(rowOf('/w/p/d').element, 'dragover').defaultPrevented).toBe(false)
    undo.push(onDropOnFolder({ accepts: () => true, drop }))
    expect(drag(rowOf('/w/p/h').element, 'dragover').defaultPrevented).toBe(false)
    drag(rowOf('/w/p/h').element, 'drop')
    expect(drop).not.toHaveBeenCalled()
  })

  it('the root that takes nothing does not take a drop on it', async () => {
    await tree('inside')
    undo.push(onDropOnFolder({ accepts: () => true, drop: vi.fn() }))
    expect(drag(rowOf('/w/p/a.txt').element, 'dragover').defaultPrevented).toBe(false)
    expect(drag(rowOf('/w/p/d').element, 'dragover').defaultPrevented).toBe(true)
  })

  it('a row dragged goes to every handler; a selected one takes the whole selection', async () => {
    await tree()
    // Paste (S6b) already takes rows dragged.
    expect(rowOf('/w/p/a.txt').attributes('draggable')).toBe('true')
    const seen = vi.fn()
    undo.push(onRowDrag(seen))
    await settle()
    expect(rowOf('/w/p/a.txt').attributes('draggable')).toBe('true')
    drag(rowOf('/w/p/a.txt').element, 'dragstart')
    expect(seen.mock.calls[0]![0].map((r: EntryRow) => r.path)).toEqual(['/w/p/a.txt'])

    setSelection('local', [row('/w/p/a.txt'), row('/w/p/b.txt')], 'main')
    drag(rowOf('/w/p/b.txt').element, 'dragstart')
    expect(seen.mock.calls[1]![0].map((r: EntryRow) => r.path)).toEqual([
      '/w/p/a.txt',
      '/w/p/b.txt',
    ])
  })
})

describe('what a drop would do (PRD-43 I4)', () => {
  async function tree(lock: 'inside' | null = null) {
    signedIn()
    answer(
      LIST('/w/p'),
      page('/w/p', [dir('d'), dir('h', { inside: true }), file('a.txt')], { parent: '/w', lock }),
    )
    await openPanel()
  }
  /** A drag event as the browser gives it: `dropEffect` `none` until someone says. */
  const drag = (path: string, type: string) => {
    const e = new Event(type, { bubbles: true, cancelable: true })
    const dataTransfer = { types: [], dropEffect: 'none' }
    Object.assign(e, { dataTransfer })
    rowOf(path).element.dispatchEvent(e)
    return { prevented: e.defaultPrevented, dropEffect: dataTransfer.dropEffect }
  }

  it('is what the pointer says; `null` takes no drop', async () => {
    await tree()
    const drop = vi.fn()
    const effect = vi.fn((target: { folder: string }) =>
      target.folder === '/w/p/d' ? ('copy' as const) : null,
    )
    undo.push(onDropOnFolder({ accepts: () => true, effect, drop }))
    expect(drag('/w/p/d', 'dragover')).toEqual({ prevented: true, dropEffect: 'copy' })
    expect(effect).toHaveBeenLastCalledWith(
      { machine: 'local', folder: '/w/p/d' },
      expect.anything(),
    )
    expect(drag('/w/p/a.txt', 'dragover')).toEqual({ prevented: false, dropEffect: 'none' })
    await settle()
    expect(wrapper.get('[data-test=tree]').attributes('data-drop')).toBe(undefined)
    expect(drag('/w/p/a.txt', 'drop').prevented).toBe(false)
    expect(drop).not.toHaveBeenCalled()
    drag('/w/p/d', 'drop')
    expect(drop).toHaveBeenCalledTimes(1)
  })

  it('is left to the browser by a handler that does not say', async () => {
    await tree()
    undo.push(onDropOnFolder({ accepts: () => true, drop: vi.fn() }))
    expect(drag('/w/p/d', 'dragover')).toEqual({ prevented: true, dropEffect: 'none' })
  })

  it('is not asked where nothing can be put', async () => {
    await tree('inside')
    const effect = vi.fn(() => 'move' as const)
    undo.push(onDropOnFolder({ accepts: () => true, effect, drop: vi.fn() }))
    expect(drag('/w/p/h', 'dragover').prevented).toBe(false)
    expect(drag('/w/p/a.txt', 'dragover').prevented).toBe(false)
    expect(effect).not.toHaveBeenCalled()
  })
})

describe('rows dragged from another list (PRD-43 I4)', () => {
  it("come with that list's machine, not the main one's", async () => {
    remote()
    answer(LIST('/w/p'), page('/w/p', [file('a.txt')], { parent: '/w' }))
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('r.txt')], { parent: '/r' }))
    await openPanel()
    panes.extra.push({
      id: 'p1',
      location: { machine: 'm1', root: '/r/x', expanded: [] },
      scrollTop: 0,
      moves: 0,
    })
    const second = mount(FilePanel, {
      props: { pane: panes.extra[0]! },
      global: { plugins: [router] },
      attachTo: document.body,
    })
    undo.push(() => {
      second.unmount()
      panes.extra = []
    })
    await settle()
    const seen = vi.fn()
    undo.push(onRowDrag(seen))
    const setData = vi.fn()
    const e = new Event('dragstart', { bubbles: true, cancelable: true })
    Object.assign(e, { dataTransfer: { setData } })
    second.get('[data-test=tree-row][data-path="/r/x/r.txt"]').element.dispatchEvent(e)
    expect(seen).toHaveBeenCalledWith([expect.objectContaining({ path: '/r/x/r.txt' })], e, 'm1')
    // Paste keeps it with the paths dragged.
    expect(JSON.parse(setData.mock.calls[0]![1])).toEqual({ machine: 'm1', paths: ['/r/x/r.txt'] })
  })
})

describe('where actions show (V1)', () => {
  async function tree() {
    signedIn()
    answer(LIST('/w/p'), page('/w/p', [dir('d'), file('a.txt'), file('b.txt')], { parent: '/w' }))
    await openPanel()
  }

  it('one on the bar shows there too, and runs on every row selected', async () => {
    const run = vi.fn()
    add(fake('fake-bar', 25, { label: () => 'Fake', bar: true, run }))
    await tree()
    await itemOf('/w/p/a.txt').trigger('click', { ctrlKey: true })
    await itemOf('/w/p/b.txt').trigger('click', { ctrlKey: true })
    await settle()
    const button = wrapper.get('[data-test=selection-bar] [data-action=fake-bar]')
    expect(button.text()).toBe('Fake')
    await button.trigger('click')
    await settle()
    const [rows, ctx] = run.mock.calls[0]!
    expect(rows.map((r: EntryRow) => r.path)).toEqual(['/w/p/a.txt', '/w/p/b.txt'])
    expect(ctx.machine).toBe('local')
    expect(ctx.where).toBe('bar')
    expect(ctx.pane).toBe('main')

    // From the menu of a row selected: all of them; of one not selected: that one.
    await openMenu('/w/p/b.txt')
    await pick('Fake')
    expect(run.mock.calls[1]![0].map((r: EntryRow) => r.path)).toEqual(['/w/p/a.txt', '/w/p/b.txt'])
    expect(run.mock.calls[1]![1].where).toBe('menu')
    await openMenu('/w/p/d')
    await pick('Fake')
    expect(run.mock.calls[2]![0].map((r: EntryRow) => r.path)).toEqual(['/w/p/d'])
  })
})

describe('the menu and the top of the panel (V1)', () => {
  async function tree() {
    signedIn()
    answer(LIST('/w/p'), page('/w/p', [dir('d'), file('a.txt')], { parent: '/w' }))
    await openPanel()
  }
  const items = () => wrapper.findAll('[data-test=row-menu] [role=menuitem]').map((i) => i.text())

  it('an item at 25 comes after Copy and before Cut; `when` false leaves it out', async () => {
    const run = vi.fn()
    add(fake('fake-25', 25, { label: () => 'Fake', when: (r) => !r.dir, run }))
    await tree()
    await openMenu('/w/p/a.txt')
    expect(items().slice(0, 5)).toEqual(['Rename', 'Copy', 'Fake', 'Cut', 'Download'])
    await pick('Fake')
    const [rows, ctx] = run.mock.calls[0]!
    expect(rows.map((r: EntryRow) => r.path)).toEqual(['/w/p/a.txt'])
    expect(ctx).toMatchObject({ machine: 'local', pane: 'main', where: 'menu' })
    await openMenu('/w/p/d')
    expect(items()).not.toContain('Fake')
  })

  it('a top button with `when` is there only while it says so', async () => {
    const wanted = ref(false)
    const when = vi.fn(() => wanted.value)
    const top = { label: () => 'Top', icon: 'plus', order: 40, run: vi.fn() }
    undo.push(registerTopAction({ ...top, id: 'fake-when', mutates: false, when }))
    undo.push(registerTopAction({ ...top, id: 'fake-mutates', mutates: true, when: () => true }))
    signedIn()
    answer(LIST('/w/p'), page('/w/p', [], { parent: '/w', lock: 'inside' }))
    await openPanel()
    const ids = () =>
      wrapper.findAll('[data-test=panel-action]').map((b) => b.attributes('data-action'))
    expect(ids()).toEqual(['upload', 'new-folder', 'fake-mutates'])
    expect(when).toHaveBeenLastCalledWith({ machine: 'local', root: '/w/p', pane: 'main' })
    wanted.value = true
    await settle()
    expect(ids()).toContain('fake-when')
    const button = (id: string) =>
      wrapper.get(`[data-test=panel-action][data-action=${id}]`).attributes('disabled')
    expect(button('fake-when')).toBe(undefined)
    // The root takes nothing: one that changes files is there, and cannot be pressed.
    expect(button('fake-mutates')).toBe('')
    wanted.value = false
    await settle()
    expect(ids()).not.toContain('fake-when')
  })

  it('a top button; one with more has an arrow listing them, one with none has none', async () => {
    const run = vi.fn()
    const second = vi.fn()
    undo.push(
      registerTopAction({
        id: 'fake-top',
        label: () => 'Fake top',
        icon: 'plus',
        order: 10,
        mutates: false,
        run,
        more: () => [
          { id: 'fake-one', label: () => 'One', run: vi.fn() },
          { id: 'fake-two', label: () => 'Two', run: second },
        ],
      }),
    )
    undo.push(
      registerTopAction({
        id: 'fake-plain',
        label: () => 'Plain',
        icon: 'plus',
        order: 30,
        mutates: false,
        run: vi.fn(),
        more: () => [],
      }),
    )
    await tree()
    const buttons = () =>
      wrapper.findAll('[data-test=panel-action]').map((b) => b.attributes('aria-label'))
    expect(buttons()).toEqual(['Upload', 'Fake top', 'New folder', 'Plain'])
    const top = wrapper.get('[data-test=panel-action][data-action=fake-top]')
    expect(top.attributes('data-tip')).toBe('Fake top')
    await top.trigger('click')
    expect(run).toHaveBeenCalledWith({ machine: 'local', root: '/w/p', pane: 'main' })

    const arrows = wrapper.findAll('[data-test=panel-action-more]')
    expect(arrows.map((a) => a.attributes('data-action'))).toEqual(['upload-more', 'fake-top-more'])
    expect(arrows[1]!.attributes('aria-haspopup')).toBe('menu')
    expect(arrows[1]!.attributes('aria-label')).toBe('Fake top')
    await arrows[1]!.trigger('click')
    await settle()
    const listed = wrapper.findAll('[data-test=panel-action-menu]')[1]!.findAll('[role=menuitem]')
    expect(listed.map((i) => i.text())).toEqual(['One', 'Two'])
    await listed[1]!.trigger('click')
    expect(second).toHaveBeenCalledWith({ machine: 'local', root: '/w/p', pane: 'main' })
  })
})
