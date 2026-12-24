// Copy path in the files panel's tree (PRD-52): the paths go to the system clipboard as they are,
// from the menu and the selection bar, and what was cut or copied in the panel stays.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { clipboard, setClipboard } from '../src/files/clipboard'
import { hideNotice } from '../src/files/notice'
import { resetTree } from '../src/files/tree'
import { clearSelection, selection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, settle, useFakeCore, wrapper } from './harness'
import {
  byTest,
  dir,
  file,
  hello,
  itemOf,
  LIST,
  menuItems,
  openMenu,
  openPanel,
  page,
  pick,
  remote,
  signedIn,
} from './tree-helpers'

useFakeCore()

const writeText = vi.fn<(text: string) => Promise<void>>()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  setClipboard(null)
  writeText.mockReset().mockResolvedValue(undefined)
  Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
})
afterEach(() => {
  closeRightPanel()
  setClipboard(null)
  hideNotice()
  Reflect.deleteProperty(navigator, 'clipboard')
})

const notice = () => byTest('file-notice')
const noticeText = () => byTest('file-notice-text').text()
const picked = () => selection('local', 'main').value

async function local() {
  signedIn()
  answer(
    LIST('/w/p'),
    page(
      '/w/p',
      [
        dir('docs'),
        dir('hub', { lock: 'hub', inside: true }),
        file('a.txt'),
        file('b c.txt'),
        file('d.txt'),
      ],
      { parent: '/w' },
    ),
  )
  await openPanel()
}

async function select(...paths: string[]) {
  for (const p of paths) await itemOf(p).trigger('click', { ctrlKey: true })
  await settle()
}

const fromBar = async () => {
  await wrapper.get('[data-test=selection-bar] [data-action=copy-path]').trigger('click')
  await settle()
}

describe('one item (V1)', () => {
  it.each(['/w/p/b c.txt', '/w/p/docs', '/w/p/hub'])('%s: its path as it is', async (path) => {
    await local()
    await openMenu(path)
    await pick('Copy path')
    expect(writeText.mock.calls).toEqual([[path]])
    expect(noticeText()).toBe('Path copied.')
    expect(notice().attributes('role')).toBe('status')
  })

  it("another machine's, also with an older Hub: the path there, without the machine", async () => {
    remote({ features: ['files'], remoteVersion: '0.8.2' })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('a.txt')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await hello()
    await openMenu('/r/x/a.txt')
    await pick('Copy path')
    expect(writeText.mock.calls).toEqual([['/r/x/a.txt']])
  })
})

describe('several items (V2)', () => {
  const chosen = ['/w/p/d.txt', '/w/p/docs', '/w/p/b c.txt']

  it('from the bar and from the menu: a line each, as selected; the selection stays', async () => {
    await local()
    await select(...chosen)
    await fromBar()
    expect(writeText.mock.calls).toEqual([[chosen.join('\n')]])
    expect(noticeText()).toBe('3 paths copied.')
    expect(picked()).toEqual(chosen)

    hideNotice()
    await openMenu('/w/p/docs')
    await pick('Copy path')
    expect(writeText.mock.calls[1]).toEqual([chosen.join('\n')])
    expect(noticeText()).toBe('3 paths copied.')
    expect(picked()).toEqual(chosen)
  })
})

describe('the clipboard cannot be written (V3)', () => {
  it('says so, for one and for several', async () => {
    writeText.mockRejectedValue(new Error('denied'))
    await local()
    await openMenu('/w/p/a.txt')
    await pick('Copy path')
    expect(noticeText()).toBe("Couldn't copy the path.")
    expect(notice().attributes('role')).toBe('alert')
    await select('/w/p/a.txt', '/w/p/d.txt')
    await fromBar()
    expect(noticeText()).toBe("Couldn't copy the paths.")
  })
})

describe('what was cut in the panel (V4)', () => {
  it('can still be pasted', async () => {
    await local()
    await openMenu('/w/p/a.txt')
    await pick('Cut')
    await openMenu('/w/p/d.txt')
    await pick('Copy path')
    expect(clipboard.value).toEqual({ machine: 'local', op: 'move', paths: ['/w/p/a.txt'] })
    await openMenu('/w/p/docs')
    expect(menuItems()).toContain('Paste')
  })
})
