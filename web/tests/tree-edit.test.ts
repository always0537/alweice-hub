// Names typed in the tree (PRD-38 C6a): a new folder in place, and renaming an item, with the
// core's reasons beside the field, Escape, and a Windows rename that changes only case
// (V8–V11a).
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { panes } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { clearSelection, provideConfirmWorkFolders, selection } from '../src/files/treeActions'
import { treeEdit } from '../src/files/treeEdit'
import { activeTab, openFile } from '../src/workspace/tabs'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, error, later, sessionOf, settle, useFakeCore, wrapper } from './harness'
import {
  byTest,
  dir,
  file,
  itemOf,
  LIST,
  listed,
  names,
  openMenu,
  openPanel,
  page,
  pick,
  rowOf,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  treeEdit.edit = null
  treeEdit.focus = null
})
afterEach(() => {
  provideConfirmWorkFolders(async () => true)
  closeRightPanel()
})

const MKDIR = 'POST /api/files/mkdir'
const RENAME = 'POST /api/files/rename'
const P = page('/w/p', [dir('docs'), file('a.md')], { parent: '/w' })
const DOCS = page('/w/p/docs', [file('x.md')], { parent: '/w/p' })

async function tree() {
  signedIn()
  answer(LIST('/w/p'), P)
  answer(LIST('/w/p/docs'), DOCS)
  await openPanel()
}

const field = () => wrapper.get('[data-test=tree-name-field]')
const fieldEl = () => field().element as HTMLInputElement
const reason = () => wrapper.find('[data-test=tree-name-error]')
async function type(text: string, key = 'Enter') {
  await field().setValue(text)
  await field().trigger('keydown', { key })
  await settle()
}
describe('a new folder (V8)', () => {
  it('opens its folder, types the name in its first row, and makes it', async () => {
    await tree()
    await openMenu('/w/p/docs')
    await pick('New folder here')
    expect(rowOf('/w/p/docs').attributes('aria-expanded')).toBe('true')
    // The first row of the folder, above what it holds.
    const input = byTest('tree-input')
    expect(Number(input.attributes('data-index'))).toBe(
      Number(rowOf('/w/p/docs').attributes('data-index')) + 1,
    )
    expect(Number(rowOf('/w/p/docs/x.md').attributes('data-index'))).toBe(
      Number(input.attributes('data-index')) + 1,
    )
    expect(document.activeElement).toBe(fieldEl())
    expect(fieldEl().value).toBe('')

    answer(MKDIR, { status: 200, body: { path: '/w/p/docs/notes' } })
    answer(LIST('/w/p/docs'), page('/w/p/docs', [dir('notes'), file('x.md')], { parent: '/w/p' }))
    await type('notes')
    expect(sent(MKDIR)).toEqual([{ path: '/w/p/docs', name: 'notes' }])
    expect(byTest('tree-input').exists()).toBe(false)
    expect(listed(LIST('/w/p/docs'))).toBe(2)
    expect(names()).toEqual(['docs', 'notes', 'x.md', 'a.md'])
    expect(document.activeElement).toBe(itemOf('/w/p/docs/notes').element)
  })

  it('in a folder already open, the field keeps the focus', async () => {
    await tree()
    await itemOf('/w/p/docs').trigger('click')
    await settle()
    await openMenu('/w/p/docs')
    await pick('New folder here')
    expect(byTest('tree-input').exists()).toBe(true)
    expect(document.activeElement).toBe(fieldEl())
  })

  it('a field left open does not hold the focus once another row is chosen', async () => {
    signedIn()
    answer(LIST('/w/p'), page('/w/p', [dir('docs'), file('a.md'), file('b.md')], { parent: '/w' }))
    await openPanel()
    await openMenu('/w/p/b.md')
    await pick('Rename')
    expect(document.activeElement).toBe(fieldEl())
    await itemOf('/w/p/docs').trigger('click', { ctrlKey: true })
    ;(itemOf('/w/p/docs').element as HTMLElement).focus()
    await itemOf('/w/p/docs').trigger('keydown', { key: 'ArrowDown' })
    await settle()
    expect(document.activeElement).toBe(itemOf('/w/p/a.md').element)
  })

  it('the top New folder does the same in the root', async () => {
    await tree()
    await wrapper.get('[data-test=panel-action][data-action=new-folder]').trigger('click')
    await settle()
    expect(byTest('tree-input').attributes('data-index')).toBe('0')
    expect(document.activeElement).toBe(fieldEl())
    answer(MKDIR, { status: 200, body: { path: '/w/p/b' } })
    answer(LIST('/w/p'), page('/w/p', [dir('b'), dir('docs'), file('a.md')], { parent: '/w' }))
    await type('b')
    expect(sent(MKDIR)).toEqual([{ path: '/w/p', name: 'b' }])
    expect(document.activeElement).toBe(itemOf('/w/p/b').element)
  })

  it('takes the place of "empty"', async () => {
    signedIn()
    answer(LIST('/w/p'), P)
    answer(LIST('/w/p/docs'), page('/w/p/docs', [], { parent: '/w/p' }))
    await openPanel()
    await openMenu('/w/p/docs')
    await pick('New folder here')
    expect(byTest('tree-input').exists()).toBe(true)
    expect(byTest('tree-empty').exists()).toBe(false)
  })
})

describe('a new folder: reasons and Escape (V9)', () => {
  it('shows the core’s reason beside the field and keeps it; another name goes again', async () => {
    await tree()
    await openMenu('/w/p/docs')
    await pick('New folder here')
    answer(
      MKDIR,
      error(400, 'NAME_INVALID', 'A name can’t contain any of these characters: \\ / : * ? " < > |'),
      error(409, 'NAME_TAKEN', 'An item named notes already exists here.'),
      error(400, 'NAME_EMPTY', 'Type a name.'),
    )
    await type('a:b')
    expect(reason().attributes('role')).toBe('alert')
    expect(reason().text()).toContain('can’t contain')
    expect(document.activeElement).toBe(fieldEl())
    await type('notes')
    expect(reason().text()).toBe('An item named notes already exists here.')
    // Nothing typed goes too: the core says why it is no name.
    await type('')
    expect(sent(MKDIR)).toEqual([
      { path: '/w/p/docs', name: 'a:b' },
      { path: '/w/p/docs', name: 'notes' },
      { path: '/w/p/docs', name: '' },
    ])
    expect(reason().text()).toBe('Type a name.')
    expect(byTest('tree-input').exists()).toBe(true)
  })

  it('Escape takes the row away, sends nothing, and gives the folder the focus', async () => {
    await tree()
    await openMenu('/w/p/docs')
    await pick('New folder here')
    await type('nope', 'Escape')
    expect(byTest('tree-input').exists()).toBe(false)
    expect(sent(MKDIR)).toEqual([])
    expect(document.activeElement).toBe(itemOf('/w/p/docs').element)
  })
})

describe('renaming (V10)', () => {
  it('types in place of the name; the tab and the tree follow the new path', async () => {
    await tree()
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    answer('GET /api/files/content?path=%2Fw%2Fp%2Fa.md&offset=0', 'pending')
    answer('GET /api/files/content?path=%2Fw%2Fp%2Ffinal.md&offset=0', 'pending')
    openFile('local', '/w/p/a.md')
    await settle()
    await openMenu('/w/p/a.md')
    await pick('Rename')
    expect(rowOf('/w/p/a.md').find('[data-test=tree-item]').exists()).toBe(false)
    expect(field().classes()).toContain('h-6')
    expect(fieldEl().value).toBe('a.md')
    expect(document.activeElement).toBe(fieldEl())
    expect([fieldEl().selectionStart, fieldEl().selectionEnd]).toEqual([0, 1])

    answer(RENAME, { status: 200, body: { path: '/w/p/final.md' } })
    answer(LIST('/w/p'), page('/w/p', [dir('docs'), file('final.md')], { parent: '/w' }))
    await type('final.md')
    expect(sent(RENAME)).toEqual([{ path: '/w/p/a.md', name: 'final.md' }])
    expect(activeTab.value).toEqual({ kind: 'file', machine: 'local', path: '/w/p/final.md' })
    expect(listed(LIST('/w/p'))).toBe(2)
    expect(names()).toEqual(['docs', 'final.md'])
    expect(document.activeElement).toBe(itemOf('/w/p/final.md').element)
  })

  it('Escape, or the same name, sends nothing; the row keeps the focus', async () => {
    await tree()
    await openMenu('/w/p/a.md')
    await pick('Rename')
    await type('b.md', 'Escape')
    expect(document.activeElement).toBe(itemOf('/w/p/a.md').element)
    await openMenu('/w/p/a.md')
    await pick('Rename')
    await type('a.md')
    expect(byTest('tree-name-field').exists()).toBe(false)
    expect(document.activeElement).toBe(itemOf('/w/p/a.md').element)
    expect(sent(RENAME)).toEqual([])
  })

  it('asks about the work folders first; no means no rename', async () => {
    const asked: string[][] = []
    provideConfirmWorkFolders(async (_m, paths) => {
      asked.push(paths)
      return false
    })
    await tree()
    await openMenu('/w/p/docs')
    await pick('Rename')
    await type('papers')
    expect(asked).toEqual([['/w/p/docs']])
    expect(sent(RENAME)).toEqual([])
    expect(byTest('tree-name-field').exists()).toBe(false)
    expect(names()).toEqual(['docs', 'a.md'])
  })
})

describe('the field’s own menu', () => {
  it('a right click in the name field is the browser’s, not the row’s', async () => {
    await tree()
    await openMenu('/w/p/a.md')
    await pick('Rename')
    const e = new MouseEvent('contextmenu', { bubbles: true, cancelable: true })
    field().element.dispatchEvent(e)
    await settle()
    expect(e.defaultPrevented).toBe(false)
    expect(wrapper.get('[data-test=row-menu]').attributes('data-open')).toBe('false')
    expect(document.activeElement).toBe(fieldEl())
  })
})

describe('Escape once the name is sent', () => {
  it('does not stop the tree, the tab and the selection following the rename', async () => {
    await tree()
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    answer('GET /api/files/content?path=%2Fw%2Fp%2Fa.md&offset=0', 'pending')
    answer('GET /api/files/content?path=%2Fw%2Fp%2Ffinal.md&offset=0', 'pending')
    openFile('local', '/w/p/a.md')
    await settle()
    await openMenu('/w/p/a.md')
    await pick('Rename')
    const slow = later()
    answer(RENAME, slow.reply)
    answer(LIST('/w/p'), page('/w/p', [dir('docs'), file('final.md')], { parent: '/w' }))
    await field().setValue('final.md')
    await field().trigger('keydown', { key: 'Enter' })
    await field().trigger('keydown', { key: 'Escape' })
    await settle()
    expect(byTest('tree-name-field').exists()).toBe(true)
    slow.give({ status: 200, body: { path: '/w/p/final.md' } })
    await settle()
    expect(activeTab.value).toEqual({ kind: 'file', machine: 'local', path: '/w/p/final.md' })
    expect(names()).toEqual(['docs', 'final.md'])
    expect(byTest('tree-name-field').exists()).toBe(false)
  })
})

describe('renaming: reasons (V11)', () => {
  it('the core’s reason shows beside the field, which stays', async () => {
    await tree()
    await openMenu('/w/p/a.md')
    await pick('Rename')
    answer(
      RENAME,
      error(409, 'NAME_TAKEN', 'An item named docs already exists here.'),
      error(400, 'NAME_RESERVED', 'CON is a name Windows keeps for itself.'),
      error(404, 'ITEM_GONE', 'This item is no longer here.'),
    )
    for (const [name, text] of [
      ['docs', 'An item named docs already exists here.'],
      ['CON', 'CON is a name Windows keeps for itself.'],
      ['c.md', 'This item is no longer here.'],
    ]) {
      await type(name!)
      expect(reason().text()).toBe(text)
      expect(reason().attributes('role')).toBe('alert')
      expect(document.activeElement).toBe(fieldEl())
    }
    expect(sent(RENAME)).toHaveLength(3)
  })
})

describe('a Windows rename of case only (V11a)', () => {
  it('shows the new case on the folder, what is open in it, and its tabs; not read again', async () => {
    answer('GET /api/hub', { status: 200, body: { api: 1, version: '0.8.0', pid: 1, os: 'windows' } })
    signedIn([sessionOf('S1', { cwd: 'C:\\w' })])
    answer('POST /api/files/stat', {
      status: 200,
      body: { items: [{ path: 'C:\\w', kind: 'dir', mtime: 1 }] },
    })
    answer(
      LIST('C:\\w'),
      page('C:\\w', [dir('Foo')], { parent: 'C:\\' }),
      page('C:\\w', [dir('foo')], { parent: 'C:\\' }),
    )
    answer(LIST('C:\\w\\Foo'), page('C:\\w\\Foo', [file('x.txt')], { parent: 'C:\\w' }))
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    answer('GET /api/files/content?path=C%3A%5Cw%5CFoo%5Cx.txt&offset=0', 'pending')
    answer('GET /api/files/content?path=C%3A%5Cw%5Cfoo%5Cx.txt&offset=0', 'pending')
    await openPanel()
    await itemOf('C:\\w\\Foo').trigger('click')
    await settle()
    openFile('local', 'C:\\w\\Foo\\x.txt')
    await settle()

    await openMenu('C:\\w\\Foo')
    await pick('Rename')
    answer(RENAME, { status: 200, body: { path: 'C:\\w\\foo' } })
    await type('foo')
    expect(sent(RENAME)).toEqual([{ path: 'C:\\w\\Foo', name: 'foo' }])
    expect(names()).toEqual(['foo', 'x.txt'])
    expect(rowOf('C:\\w\\foo\\x.txt').attributes('data-path')).toBe('C:\\w\\foo\\x.txt')
    expect(panes.main.location?.expanded).toEqual(['C:\\w\\foo'])
    expect(activeTab.value).toEqual({ kind: 'file', machine: 'local', path: 'C:\\w\\foo\\x.txt' })
    expect(listed(LIST('C:\\w\\Foo'))).toBe(1)
    expect(listed(LIST('C:\\w\\foo'))).toBe(0)
    expect(document.activeElement).toBe(itemOf('C:\\w\\foo').element)
  })
})

describe('what the field belongs to', () => {
  it('the top New folder waits for the root to be read', async () => {
    signedIn()
    answer(LIST('/w/p'), 'pending')
    await openPanel()
    const top = wrapper.get('[data-test=panel-action][data-action=new-folder]')
    expect(top.attributes()).toHaveProperty('disabled')
  })

  it('goes once the panel shows another root', async () => {
    await tree()
    await openMenu('/w/p/a.md')
    await pick('Rename')
    expect(byTest('tree-name-field').exists()).toBe(true)
    answer(LIST('/w/p/docs'), DOCS)
    await openMenu('/w/p/docs')
    await pick('Set as root')
    expect(treeEdit.edit).toBe(null)
    expect(byTest('tree-name-field').exists()).toBe(false)
  })
})

describe('renaming what is selected', () => {
  it('the selection follows the new paths', async () => {
    await tree()
    await itemOf('/w/p/docs').trigger('click')
    await settle()
    await itemOf('/w/p/docs/x.md').trigger('click', { ctrlKey: true })
    await itemOf('/w/p/a.md').trigger('click', { ctrlKey: true })
    await settle()
    await openMenu('/w/p/docs')
    await pick('Rename')
    answer(RENAME, { status: 200, body: { path: '/w/p/papers' } })
    answer(LIST('/w/p'), page('/w/p', [dir('papers'), file('a.md')], { parent: '/w' }))
    answer(LIST('/w/p/papers'), page('/w/p/papers', [file('x.md')], { parent: '/w/p' }))
    await type('papers')
    expect(selection('local', 'main').value).toEqual(['/w/p/papers/x.md', '/w/p/a.md'])
    expect(
      wrapper.findAll('[data-test=tree-row][data-selected]').map((r) => r.attributes('data-path')),
    ).toEqual(['/w/p/papers/x.md', '/w/p/a.md'])
  })
})
