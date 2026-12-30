// Where uploading starts (PRD-38 S7 V1): the top Upload button and its arrow, the folder menu's
// items, which folders offer them, and where what is chosen goes.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetTree } from '../src/files/tree'
import { clearSelection, contextOf, menuActionsFor, type EntryRow } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, lastSocket, setTouchPrimary, settle, useFakeCore, wrapper } from './harness'
import {
  dir,
  file,
  hello,
  LIST,
  menuItem,
  menuItems,
  openMenu,
  openPanel,
  page,
  pick,
  remote,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()

/** The inputs `click()` was called on, by their `data-test`. */
let clicked: string[] = []
beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  clicked = []
  vi.spyOn(HTMLInputElement.prototype, 'click').mockImplementation(function (this: HTMLInputElement) {
    clicked.push(this.dataset.test ?? '')
  })
})
afterEach(() => {
  vi.restoreAllMocks()
  closeRightPanel()
})

const PLAN = 'POST /api/files/upload/plan'

async function local() {
  signedIn()
  answer(
    LIST('/w/p'),
    page(
      '/w/p',
      [
        dir('docs'),
        dir('up', { lock: 'hub', inside: false }),
        dir('hub', { lock: 'hub', inside: true }),
        file('a.txt'),
      ],
      { parent: '/w' },
    ),
  )
  answer(PLAN, { status: 200, body: { items: [], conflicts: [] } })
  await openPanel()
}

const topButtons = () =>
  wrapper.findAll('[data-test=panel-action]').map((b) => b.attributes('aria-label'))
const upload = () => wrapper.get('[data-test=panel-action][data-action=upload]')
const arrow = () => wrapper.find('[data-test=panel-action-more][data-action=upload-more]')
const input = (t: string) => wrapper.get(`[data-test=${t}]`).element as HTMLInputElement

/** The browser gives `input` the files chosen. */
async function choose(t: string, files: File[]) {
  const el = input(t)
  Object.defineProperty(el, 'files', { value: files, configurable: true })
  el.dispatchEvent(new Event('change'))
  await settle()
}

describe('the top Upload button (V1)', () => {
  it('is one of only two buttons, and opens the chooser for files', async () => {
    await local()
    expect(topButtons()).toEqual(['Upload', 'New folder'])
    expect(input('upload-input').type).toBe('file')
    expect(input('upload-input').multiple).toBe(true)
    await upload().trigger('click')
    expect(clicked).toEqual(['upload-input'])
  })

  it('on a computer, its arrow offers files or a folder', async () => {
    await local()
    expect(arrow().attributes('aria-haspopup')).toBe('menu')
    await arrow().trigger('click')
    await settle()
    const items = wrapper.findAll('[data-test=panel-action-menu] [role=menuitem]')
    expect(items.map((i) => i.text())).toEqual(['Upload files', 'Upload folder'])
    await items[0]!.trigger('click')
    expect(clicked).toEqual(['upload-input'])
    await arrow().trigger('click')
    await settle()
    await wrapper.findAll('[data-test=panel-action-menu] [role=menuitem]')[1]!.trigger('click')
    expect(clicked).toEqual(['upload-input', 'upload-folder-input'])
    expect(input('upload-folder-input').webkitdirectory).toBe(true)
  })

  it('on touch, there is no arrow, and the buttons are larger', async () => {
    setTouchPrimary(true)
    await local()
    expect(upload().classes()).toContain('size-8')
    expect(topButtons()).toEqual(['Upload', 'New folder'])
    expect(arrow().exists()).toBe(false)
  })

  it('files chosen go into the root', async () => {
    await local()
    await upload().trigger('click')
    await choose('upload-input', [new File(['abc'], 'a.txt')])
    expect(sent(PLAN)).toEqual([
      { dest: '/w/p', items: [{ rel: 'a.txt', kind: 'file', size: 3 }] },
    ])
  })
})

describe('the folder menu (V1)', () => {
  it('a folder offers Upload here and Upload folder; a file neither', async () => {
    await local()
    await openMenu('/w/p/docs')
    expect(menuItems()).toEqual([
      'Rename',
      'Copy',
      'Cut',
      'Copy path',
      'Download as zip',
      'Delete',
      'Delete permanently',
      'Upload here',
      'Upload folder',
      'New folder here',
      'Set as root',
    ])
    await openMenu('/w/p/a.txt')
    expect(menuItems()).not.toContain('Upload here')
  })

  it('Upload here chooses files, Upload folder a folder, for that folder', async () => {
    await local()
    await openMenu('/w/p/docs')
    await pick('Upload here')
    expect(clicked).toEqual(['upload-input'])
    await choose('upload-input', [new File(['abc'], 'a.txt')])
    await openMenu('/w/p/docs')
    await pick('Upload folder')
    expect(clicked).toEqual(['upload-input', 'upload-folder-input'])
    const shot = new File(['xy'], 'a.png')
    Object.defineProperty(shot, 'webkitRelativePath', { value: 'shots/a.png' })
    await choose('upload-folder-input', [shot])
    expect(sent(PLAN)).toEqual([
      { dest: '/w/p/docs', items: [{ rel: 'a.txt', kind: 'file', size: 3 }] },
      { dest: '/w/p/docs', items: [{ rel: 'shots/a.png', kind: 'file', size: 2 }] },
    ])
  })

  it('on touch, only Upload here', async () => {
    setTouchPrimary(true)
    await local()
    await openMenu('/w/p/docs')
    expect(menuItems()).toContain('Upload here')
    expect(menuItems()).not.toContain('Upload folder')
  })

  it('a protected folder that takes items offers both; one that takes nothing neither', async () => {
    await local()
    await openMenu('/w/p/up')
    expect(menuItems()).toEqual(
      expect.arrayContaining(['Upload here', 'Upload folder']),
    )
    expect(menuItem('Upload here').exists()).toBe(true)
    await openMenu('/w/p/hub')
    expect(menuItems()).not.toContain('Upload here')
    expect(menuItems()).not.toContain('Upload folder')
  })

  it('an older remote Hub, or offline, offers neither', async () => {
    remote({ features: ['files'], remoteVersion: '0.8.2' })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('d')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openMenu('/r/x/d')
    expect(menuItems()).toEqual(['Copy path', 'Download as zip', 'Set as root'])
    expect(upload().attributes()).toHaveProperty('disabled')
  })

  it('offline, neither', async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('d')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openMenu('/r/x/d')
    expect(menuItems()).toEqual(expect.arrayContaining(['Upload here', 'Upload folder']))
    lastSocket().serverSend({
      machine: 'local',
      seq: 9,
      type: 'machine.state',
      session: null,
      data: { id: 'm1', state: 'offline' },
    })
    await settle()
    const d: EntryRow = {
      kind: 'entry',
      key: 'm1\u0000/r/x/d',
      path: '/r/x/d',
      name: 'd',
      dir: true,
      hidden: false,
      depth: 0,
      expanded: false,
      lock: null,
      inside: false,
    }
    const ctx = contextOf('m1', 'menu', 'main')
    const ids = menuActionsFor([d], ctx).map((a) => a.id)
    expect(ids).not.toContain('upload-here')
    expect(ids).not.toContain('upload-folder-here')
  })
})
