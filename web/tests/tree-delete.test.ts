// Deleting items of the tree (PRD-38 C6a): into the trash without asking, Undo, the work-folder
// question saying no, and a disk without a trash (V12–V14). Then Delete permanently (PRD-47):
// asked first, through the trash and out of it.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { hideNotice } from '../src/files/notice'
import { resetTree } from '../src/files/tree'
import { clearSelection, provideConfirmWorkFolders, selection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, calls, settle, useFakeCore, wrapper } from './harness'
import {
  byTest,
  dir,
  file,
  iconName,
  itemOf,
  LIST,
  listed,
  menuItems,
  openMenu,
  openPanel,
  page,
  pick,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  hideNotice()
})
afterEach(() => {
  provideConfirmWorkFolders(async () => true)
  hideNotice()
  closeRightPanel()
})

const DELETE = 'POST /api/files/delete'
const RESTORE = 'POST /api/files/trash/restore'
const P = page('/w/p', [file('a.txt'), file('b.txt'), file('x.txt')], { parent: '/w' })

async function tree() {
  signedIn()
  answer(LIST('/w/p'), P)
  await openPanel()
}
const deleted = (...items: unknown[]) => ({ status: 200, body: { items } })
const noticeText = () => byTest('file-notice-text').text()

describe('deleting (V12)', () => {
  it('from the menu: asks nothing, goes to the trash, and offers Undo', async () => {
    const asked: string[][] = []
    provideConfirmWorkFolders(async (_m, paths) => {
      asked.push(paths)
      return true
    })
    await tree()
    answer(DELETE, deleted({ path: '/w/p/a.txt', trashId: 't1' }))
    await openMenu('/w/p/a.txt')
    await pick('Delete')
    expect(asked).toEqual([['/w/p/a.txt']])
    expect(sent(DELETE)).toEqual([{ paths: ['/w/p/a.txt'], forever: false }])
    expect(byTest('forever-confirm').exists()).toBe(false)
    expect(noticeText()).toBe('Deleted a.txt.')
    expect(byTest('file-notice-undo').text()).toBe('Undo')
  })

  it('from the bar: all of them, the selection cleared; Undo puts them all back', async () => {
    await tree()
    await itemOf('/w/p/a.txt').trigger('click', { ctrlKey: true })
    await itemOf('/w/p/b.txt').trigger('click', { ctrlKey: true })
    await settle()
    answer(
      DELETE,
      deleted({ path: '/w/p/a.txt', trashId: 't1' }, { path: '/w/p/b.txt', trashId: 't2' }),
    )
    answer(LIST('/w/p'), page('/w/p', [file('x.txt')], { parent: '/w' }))
    await wrapper.get('[data-test=selection-bar] [data-action=delete]').trigger('click')
    await settle()
    expect(sent(DELETE)).toEqual([{ paths: ['/w/p/a.txt', '/w/p/b.txt'], forever: false }])
    expect(noticeText()).toBe('Deleted 2 items.')
    expect(selection('local', 'main').value).toEqual([])
    expect(byTest('selection-bar').exists()).toBe(false)

    answer(RESTORE, {
      status: 200,
      body: {
        items: [
          { id: 't1', path: '/w/p/a.txt' },
          { id: 't2', path: '/w/p/b.txt' },
        ],
      },
    })
    await byTest('file-notice-undo').trigger('click')
    expect(byTest('file-notice').exists()).toBe(false)
    await settle()
    expect(sent(RESTORE)).toEqual([{ ids: ['t1', 't2'] }])
    expect(noticeText()).toBe('Restored 2 items.')
  })
})

describe('a folder and an item in it', () => {
  it('only the folder is sent: the item goes with it', async () => {
    signedIn()
    answer(LIST('/w/p'), page('/w/p', [dir('d'), file('a.txt')], { parent: '/w' }))
    answer(LIST('/w/p/d'), page('/w/p/d', [file('in.txt')], { parent: '/w/p' }))
    await openPanel()
    await itemOf('/w/p/d').trigger('click')
    await settle()
    await itemOf('/w/p/d/in.txt').trigger('click', { ctrlKey: true })
    await itemOf('/w/p/d').trigger('click', { ctrlKey: true })
    await settle()
    answer(DELETE, deleted({ path: '/w/p/d', trashId: 't1' }))
    await wrapper.get('[data-test=selection-bar] [data-action=delete]').trigger('click')
    await settle()
    expect(sent(DELETE)).toEqual([{ paths: ['/w/p/d'], forever: false }])
    expect(noticeText()).toBe('Deleted d.')
  })
})

describe('the work-folder question (V13)', () => {
  it('saying no deletes nothing', async () => {
    provideConfirmWorkFolders(async () => false)
    await tree()
    await openMenu('/w/p/a.txt')
    await pick('Delete')
    expect(sent(DELETE)).toEqual([])
    expect(byTest('file-notice').exists()).toBe(false)
  })
})

describe('a disk without a trash (V14)', () => {
  async function deleteThree() {
    await tree()
    for (const name of ['a.txt', 'b.txt', 'x.txt']) {
      await itemOf(`/w/p/${name}`).trigger('click', { ctrlKey: true })
    }
    await settle()
    answer(
      DELETE,
      deleted(
        { path: '/w/p/a.txt', trashId: 't1' },
        {
          path: '/w/p/b.txt',
          error: { code: 'NO_TRASH', message: "This drive can't keep deleted items." },
        },
        { path: '/w/p/x.txt', error: { code: 'IN_USE', message: 'x.txt is in use.' } },
      ),
      deleted({ path: '/w/p/b.txt' }),
    )
    await wrapper.get('[data-test=selection-bar] [data-action=delete]').trigger('click')
    await settle()
  }

  it('asks about those, deletes them forever if told, and tells both rounds as one', async () => {
    await deleteThree()
    const dialog = byTest('forever-confirm')
    expect(dialog.get('h2').text()).toBe("Can't move this to the trash here. Delete it permanently?")
    expect(dialog.findAll('li').map((l) => l.text())).toEqual(['b.txt'])
    expect(byTest('forever-cancel').text()).toBe('Cancel')
    await byTest('forever-delete').trigger('click')
    await settle()
    expect(sent(DELETE)).toEqual([
      { paths: ['/w/p/a.txt', '/w/p/b.txt', '/w/p/x.txt'], forever: false },
      { paths: ['/w/p/b.txt'], forever: true },
    ])
    expect(noticeText()).toBe('Deleted 2 of 3. 1 failed.')
    await byTest('file-notice-details').trigger('click')
    expect(wrapper.findAll('[data-test=file-notice-list] li').map((l) => l.text())).toEqual([
      'x.txt — in use by another program',
    ])

    answer(RESTORE, { status: 200, body: { items: [{ id: 't1', path: '/w/p/a.txt' }] } })
    await byTest('file-notice-undo').trigger('click')
    await settle()
    expect(sent(RESTORE)).toEqual([{ ids: ['t1'] }])
  })

  it('is asked where it shows also while Recently deleted hides the tree', async () => {
    await deleteThree()
    const dialog = byTest('forever-confirm').element
    expect(wrapper.get('[data-test=tree]').element.contains(dialog)).toBe(false)
    expect(wrapper.get('[data-test=panel-footer]').element.contains(dialog)).toBe(true)
  })

  it('Cancel leaves them, failed with the core’s reason', async () => {
    await deleteThree()
    await byTest('forever-cancel').trigger('click')
    await settle()
    expect(sent(DELETE)).toHaveLength(1)
    expect(byTest('forever-confirm').exists()).toBe(false)
    expect(noticeText()).toBe('Deleted 1 of 3. 2 failed.')
    await byTest('file-notice-details').trigger('click')
    expect(wrapper.findAll('[data-test=file-notice-list] li').map((l) => l.text())).toEqual([
      "b.txt — This drive can't keep deleted items.",
      'x.txt — in use by another program',
    ])
  })
})

describe('Delete permanently (PRD-47)', () => {
  const OUT = 'POST /api/files/trash/delete'
  const ok = { status: 200, body: {} }
  const failed = { status: 500, body: { error: { code: 'FAILED', message: 'No.' } } }
  const inUse = { path: '/w/p/x.txt', error: { code: 'IN_USE', message: 'x.txt is in use.' } }
  const noTrash = { path: '/w/p/b.txt', error: { code: 'NO_TRASH', message: 'No trash.' } }
  const trashed = (name: string, id: string) => ({ path: `/w/p/${name}`, trashId: id })
  const title = () => byTest('forever-confirm').get('h2').text()
  const listedNames = () => byTest('forever-confirm').findAll('li').map((l) => l.text())
  const reads = () => listed(LIST('/w/p'))

  async function press(test: string) {
    await byTest(test).trigger('click')
    await settle()
  }
  async function pressBar() {
    await wrapper
      .get('[data-test=selection-bar] [data-action=delete-permanently]')
      .trigger('click')
    await settle()
  }
  async function ask(...chosen: string[]) {
    await tree()
    for (const name of chosen) await itemOf(`/w/p/${name}`).trigger('click', { ctrlKey: true })
    await settle()
    await pressBar()
  }
  async function details() {
    await press('file-notice-details')
    return wrapper.findAll('[data-test=file-notice-list] li').map((l) => l.text())
  }

  it('comes after Delete in the menu and on the bar; a protected item has neither', async () => {
    signedIn()
    answer(LIST('/w/p'), page('/w/p', [file('a.txt'), file('hub', { lock: 'hub' })], { parent: '/w' }))
    await openPanel()
    await openMenu('/w/p/a.txt')
    expect(menuItems().slice(-2)).toEqual(['Delete', 'Delete permanently'])
    await openMenu('/w/p/hub')
    expect(menuItems().filter((i) => i.startsWith('Delete'))).toEqual([])
    const bar = () =>
      wrapper.findAll('[data-test=selection-bar] [data-action]').map((b) => iconName(b) ?? '')
    await itemOf('/w/p/a.txt').trigger('click', { ctrlKey: true })
    await settle()
    expect(bar().slice(-2)).toEqual(['Delete', 'Delete permanently'])
    await itemOf('/w/p/hub').trigger('click', { ctrlKey: true })
    await settle()
    expect(bar().filter((i) => i.startsWith('Delete'))).toEqual([])
  })

  it('from the menu: asks about the item by its name', async () => {
    await tree()
    await openMenu('/w/p/a.txt')
    await pick('Delete permanently')
    expect(title()).toBe("Delete a.txt permanently? This can't be undone.")
    expect(listedNames()).toEqual([])
    expect(byTest('forever-delete').text()).toBe('Delete permanently')
  })

  it.each([
    ['Cancel', () => press('forever-cancel')],
    [
      'closing it',
      async () => {
        await byTest('forever-confirm').get('[aria-label=Close]').trigger('click')
        await settle()
      },
    ],
  ])('%s sends nothing and keeps the selection', async (_name, close) => {
    await ask('a.txt', 'b.txt')
    expect(title()).toBe("Delete 2 items permanently? This can't be undone.")
    expect(listedNames()).toEqual(['a.txt', 'b.txt'])
    expect(sent(DELETE)).toEqual([])
    await close()
    expect(byTest('forever-confirm').exists()).toBe(false)
    expect(sent(DELETE)).toEqual([])
    expect(sent(OUT)).toEqual([])
    expect(selection('local', 'main').value).toEqual(['/w/p/a.txt', '/w/p/b.txt'])
    expect(byTest('file-notice').exists()).toBe(false)
  })

  it('goes into the trash and out of it, without Undo', async () => {
    await ask('a.txt', 'b.txt')
    answer(DELETE, deleted(trashed('a.txt', 't1'), trashed('b.txt', 't2')))
    answer(OUT, ok)
    const before = reads()
    await press('forever-delete')
    expect(sent(DELETE)).toEqual([{ paths: ['/w/p/a.txt', '/w/p/b.txt'], forever: false }])
    expect(sent(OUT)).toEqual([{ ids: ['t1', 't2'] }])
    const order = calls.map((c) => `${c.method} ${c.path}`).filter((k) => k === DELETE || k === OUT)
    expect(order).toEqual([DELETE, OUT])
    expect(noticeText()).toBe('Deleted 2 items.')
    expect(byTest('file-notice-undo').exists()).toBe(false)
    expect(selection('local', 'main').value).toEqual([])
    expect(reads()).toBeGreaterThan(before)
  })

  it('deletes what has no trash with `forever`, without asking again', async () => {
    await ask('a.txt', 'b.txt')
    answer(DELETE, deleted(trashed('a.txt', 't1'), noTrash), deleted({ path: '/w/p/b.txt' }))
    answer(OUT, ok)
    await press('forever-delete')
    expect(byTest('forever-confirm').exists()).toBe(false)
    expect(sent(DELETE)).toEqual([
      { paths: ['/w/p/a.txt', '/w/p/b.txt'], forever: false },
      { paths: ['/w/p/b.txt'], forever: true },
    ])
    expect(sent(OUT)).toEqual([{ ids: ['t1'] }])
    expect(noticeText()).toBe('Deleted 2 items.')
    expect(byTest('file-notice-undo').exists()).toBe(false)
  })

  it('an item that fails is listed with why; the others are deleted', async () => {
    await ask('a.txt', 'x.txt')
    answer(DELETE, deleted(trashed('a.txt', 't1'), inUse))
    answer(OUT, ok)
    await press('forever-delete')
    expect(sent(OUT)).toEqual([{ ids: ['t1'] }])
    expect(noticeText()).toBe('Deleted 1 of 2. 1 failed.')
    expect(byTest('file-notice-undo').exists()).toBe(false)
    expect(await details()).toEqual(['x.txt — in use by another program'])
  })

  it('says what is still in Recently deleted when it could not be deleted from there', async () => {
    await ask('a.txt', 'b.txt')
    answer(DELETE, deleted(trashed('a.txt', 't1'), trashed('b.txt', 't2')))
    answer(OUT, failed)
    const before = reads()
    await press('forever-delete')
    expect(noticeText()).toBe('Deleted 0 of 2. 2 failed.')
    expect(byTest('file-notice-undo').exists()).toBe(false)
    // They have left the folder all the same.
    expect(reads()).toBeGreaterThan(before)
    expect(await details()).toEqual([
      'a.txt — still in Recently deleted',
      'b.txt — still in Recently deleted',
    ])
  })

  it('asks about a work folder first; only then whether to delete permanently', async () => {
    let go = false
    provideConfirmWorkFolders(async () => go)
    await ask('a.txt')
    expect(byTest('forever-confirm').exists()).toBe(false)
    expect(sent(DELETE)).toEqual([])
    go = true
    await pressBar()
    expect(title()).toBe("Delete a.txt permanently? This can't be undone.")
    expect(sent(DELETE)).toEqual([])
  })

  it('a folder and an item in it: only the folder is asked about and sent', async () => {
    signedIn()
    answer(LIST('/w/p'), page('/w/p', [dir('d'), file('a.txt')], { parent: '/w' }))
    answer(LIST('/w/p/d'), page('/w/p/d', [file('in.txt')], { parent: '/w/p' }))
    await openPanel()
    await itemOf('/w/p/d').trigger('click')
    await settle()
    for (const path of ['/w/p/d/in.txt', '/w/p/d', '/w/p/a.txt']) {
      await itemOf(path).trigger('click', { ctrlKey: true })
    }
    await settle()
    await pressBar()
    expect(title()).toBe("Delete 2 items permanently? This can't be undone.")
    expect(listedNames()).toEqual(['d', 'a.txt'])
    answer(DELETE, deleted(trashed('d', 't1'), trashed('a.txt', 't2')))
    answer(OUT, ok)
    await press('forever-delete')
    expect(sent(DELETE)).toEqual([{ paths: ['/w/p/d', '/w/p/a.txt'], forever: false }])
  })
})
