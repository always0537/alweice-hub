import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { downloadUrl } from '../src/files/api'
import { panes } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { clearSelection, registerRowAction, type BarAction } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, lastSocket, setTouchPrimary, settle, useFakeCore, wrapper } from './harness'
import {
  dir,
  file,
  hello,
  itemOf,
  LIST,
  menu,
  menuItem,
  menuItems,
  menuNotes,
  menuOpen,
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

const changing = (label: string, order: number, over: Partial<Omit<BarAction, 'bar' | 'icon'>> = {}) =>
  undo.push(
    registerRowAction({
      id: `fake-${label}`,
      label: () => label,
      order,
      mutates: true,
      when: () => true,
      run: () => {},
      ...over,
    }),
  )

const newFolder = () => wrapper.get('[data-test=panel-action][data-action=new-folder]')

const P = page('/w/p', [dir('docs'), file('a.txt')], { parent: '/w' })

async function local(p = P) {
  signedIn()
  answer(LIST('/w/p'), p)
  await openPanel()
}

describe('the menu (V2)', () => {
  it('a file lists its items, a folder its own too, by order', async () => {
    await local()
    const more = rowOf('/w/p/a.txt').get('[data-test=tree-menu]')
    expect(more.attributes('aria-label')).toBe('More actions')
    expect(more.attributes('aria-haspopup')).toBe('menu')
    await openMenu('/w/p/a.txt')
    expect(menuOpen()).toBe(true)
    expect(menuItems()).toEqual(['Rename', 'Copy', 'Cut', 'Copy path', 'Download', 'Delete', 'Delete permanently'])
    expect(more.attributes('aria-expanded')).toBe('true')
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
      'Open terminal here',
      'Set as root',
    ])
  })

  it('with a mouse, "⋯" shows on hover or focus; on touch, always', async () => {
    await local()
    const shown = () => rowOf('/w/p/a.txt').get('[data-test=tree-menu]').element.parentElement!
    expect([...shown().classList]).toEqual(
      expect.arrayContaining(['opacity-0', 'group-hover:opacity-100', 'group-focus-within:opacity-100']),
    )
    wrapper.unmount()
    setTouchPrimary(true)
    await local()
    expect(shown().classList).toContain('opacity-100')
    expect(shown().classList).not.toContain('opacity-0')
  })

  it('a right click opens the same menu where the pointer is, not the browser’s', async () => {
    await local()
    const e = new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 40, clientY: 60 })
    rowOf('/w/p/a.txt').element.dispatchEvent(e)
    await settle()
    expect(e.defaultPrevented).toBe(true)
    expect(menuOpen()).toBe(true)
    expect(menuItems()).toEqual(['Rename', 'Copy', 'Cut', 'Copy path', 'Download', 'Delete', 'Delete permanently'])
    expect(menu().attributes('style')).toContain('left: 40px')
    expect(menu().attributes('style')).toContain('top: 60px')
  })

  it('ContextMenu and Shift+F10 open it from the keys; Escape gives the focus back', async () => {
    await local()
    const item = itemOf('/w/p/docs')
    ;(item.element as HTMLElement).focus()
    await item.trigger('keydown', { key: 'ContextMenu' })
    await settle()
    expect(menuOpen()).toBe(true)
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
      'Open terminal here',
      'Set as root',
    ])
    expect(document.activeElement?.textContent?.trim()).toBe('Rename')

    await menu().trigger('keydown', { key: 'Escape' })
    await settle()
    expect(menuOpen()).toBe(false)
    expect(document.activeElement).toBe(itemOf('/w/p/docs').element)

    await itemOf('/w/p/docs').trigger('keydown', { key: 'F10' })
    await settle()
    expect(menuOpen()).toBe(false)
    await itemOf('/w/p/docs').trigger('keydown', { key: 'F10', shiftKey: true })
    await settle()
    expect(menuOpen()).toBe(true)
  })
})

describe('protected items (V3)', () => {
  it('say why, and keep only what does not change them', async () => {
    changing('Change', 15)
    await local(
      page(
        '/w/p',
        [
          dir('hub', { lock: 'hub', inside: true }),
          dir('up', { lock: 'hub', inside: false }),
          dir('trash', { lock: 'trash', inside: true }),
          dir('home', { lock: 'root' }),
          file('a.txt'),
        ],
        { parent: '/w' },
      ),
    )
    await openMenu('/w/p/hub')
    expect(menuNotes()).toEqual(['Hub needs this folder.'])
    expect(menuItems()).toEqual([
      'Copy',
      'Copy path',
      'Download as zip',
      'Open terminal here',
      'Set as root',
    ])
    await openMenu('/w/p/up')
    expect(menuNotes()).toEqual(['Hub needs this folder.'])
    expect(menuItems()).toEqual([
      'Copy',
      'Copy path',
      'Download as zip',
      'Upload here',
      'Upload folder',
      'New folder here',
      'Open terminal here',
      'Set as root',
    ])
    await openMenu('/w/p/trash')
    expect(menuNotes()).toEqual(['Use Recently deleted to manage the trash.'])
    await openMenu('/w/p/home')
    expect(menuNotes()).toEqual(["Drives and your home folder can't be changed."])
    expect(menuItems()).toEqual([
      'Copy',
      'Copy path',
      'Download as zip',
      'Upload here',
      'Upload folder',
      'New folder here',
      'Open terminal here',
      'Set as root',
    ])
    await openMenu('/w/p/a.txt')
    expect(menuNotes()).toEqual([])
    expect(menuItems()).toEqual(['Rename', 'Change', 'Copy', 'Cut', 'Copy path', 'Download', 'Delete', 'Delete permanently'])
    expect(newFolder().attributes()).not.toHaveProperty('disabled')
  })

  it('a root nothing may be put in: the top New folder cannot be pressed', async () => {
    await local(page('/w/p', [file('a.txt')], { parent: '/w', lock: 'inside' }))
    expect(newFolder().attributes('aria-label')).toBe('New folder')
    expect(newFolder().attributes()).toHaveProperty('disabled')
  })
})

describe('an older remote Hub, and offline (V4)', () => {
  const machineEvent = async (type: string, data: unknown) => {
    lastSocket().serverSend({ machine: 'local', seq: 9, type, session: null, data })
    await settle()
  }

  it('a Hub that cannot change files says to update it, without the changing items', async () => {
    changing('Change', 15)
    remote({ features: ['files'], remoteVersion: '0.8.2' })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('d'), file('a.txt')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    const outdated = 'B runs Hub 0.8.2. Update it in Machines to manage its files.'
    await openMenu('/r/x/a.txt')
    expect(menuNotes()).toEqual([outdated])
    expect(menuItems()).toEqual(['Copy path', 'Download'])
    await openMenu('/r/x/d')
    expect(menuItems()).toEqual(['Copy path', 'Download as zip', 'Set as root'])
    expect(newFolder().attributes()).toHaveProperty('disabled')
    expect(newFolder().attributes('data-tip')).toBe(outdated)
    const arrow = wrapper.get('[data-test=panel-action-more]')
    expect(arrow.attributes()).toHaveProperty('disabled')
    expect(arrow.attributes('data-tip')).toBe(outdated)
  })

  it('offline, "⋯" cannot be pressed', async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('a.txt')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    expect(rowOf('/r/x/a.txt').get('[data-test=tree-menu]').attributes()).not.toHaveProperty(
      'disabled',
    )
    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    expect(rowOf('/r/x/a.txt').get('[data-test=tree-menu]').attributes()).toHaveProperty(
      'disabled',
    )
    rowOf('/r/x/a.txt').element.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true }),
    )
    await settle()
    expect(menuOpen()).toBe(false)
  })
})

describe('one button per row (V18a)', () => {
  it('only "⋯": Set as root and Download are in its menu', async () => {
    await local()
    for (const path of ['/w/p/docs', '/w/p/a.txt']) {
      const buttons = rowOf(path).findAll('button, a')
      expect(buttons.map((b) => b.attributes('data-test'))).toEqual(['tree-item', 'tree-menu'])
    }
    expect(wrapper.find('[data-test=tree-set-root]').exists()).toBe(false)
    expect(wrapper.find('[data-test=tree-download]').exists()).toBe(false)

    await openMenu('/w/p/a.txt')
    const download = menuItem('Download')
    expect(download.element.tagName).toBe('A')
    expect(download.attributes('href')).toBe(downloadUrl('local', '/w/p/a.txt'))
    expect(download.attributes()).toHaveProperty('download')
    await openMenu('/w/p/docs')
    expect(menuItem('Download as zip').attributes('href')).toBe(downloadUrl('local', '/w/p/docs'))

    answer(LIST('/w/p/docs'), page('/w/p/docs', [], { parent: '/w/p' }))
    await pick('Set as root')
    expect(panes.main.location?.root).toBe('/w/p/docs')
  })
})

describe('Open terminal here', () => {
  it('opens the New dialog with Terminal and the folder', async () => {
    answer('GET /api/terminals/options', {
      status: 200,
      body: { shells: [{ id: 'login', name: 'bash' }], lastShell: null, folders: [] },
    })
    await local()
    await openMenu('/w/p/docs')
    await pick('Open terminal here')
    expect(wrapper.get('#new-conversation-agent').text()).toBe('Terminal')
    const folder = wrapper.get<HTMLInputElement>('#new-conversation-folder')
    expect(folder.element.value).toBe('/w/p/docs')
    expect(folder.attributes('readonly')).toBeDefined()
  })

  it.each([
    ['is there on another machine with terminals', ['files', 'files-manage', 'terminals'], true],
    ['is not there when its Hub has none', ['files', 'files-manage'], false],
  ])('%s', async (_name, features, isThere) => {
    remote({ features })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('d')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openMenu('/r/x/d')
    expect(menuItems().includes('Open terminal here')).toBe(isThere)
  })
})
