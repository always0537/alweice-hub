// Asking before changing a folder a chat works in (PRD-38 C6b, decision 20): which chats it
// names, the answer, and the changes that ask first (V9, V10).
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { setClipboard } from '../src/files/clipboard'
import { hideNotice } from '../src/files/notice'
import { resetPasteResults } from '../src/files/pasteResults'
import { resetTree } from '../src/files/tree'
import { clearSelection, confirmWorkFolders } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, sessionOf, settle, useFakeCore } from './harness'
import {
  dir,
  file,
  hello,
  LIST,
  m1,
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
  setClipboard(null)
  resetPasteResults()
})
afterEach(() => {
  closeRightPanel()
  hideNotice()
})

const A = sessionOf('SA', { title: 'A', cwd: '/w/p', turnRunning: true })
const B = sessionOf('SB', { title: 'B', cwd: '/w/p/sub' })
const C = sessionOf('SC', { title: 'C', cwd: '/w/q' })

/** This machine with A, B and C, and machine m1 (`os`) with `there`; the panel at `/w`. */
async function chats(there: Session[], os: MachineView['os'] = 'linux') {
  signedIn([A, B, C], [{ ...m1, os }])
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: there, seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  for (const s of there) answer(`GET /api/machines/m1/api/sessions/${s.id}/items`, 'pending')
  answer(LIST('/w/p'), page('/w/p', [dir('other'), dir('sub'), file('a.txt')], { parent: '/w' }))
  await openPanel('/sessions/SA')
  await hello()
}

const dialog = () => document.querySelector('dialog[open]')
const title = () => dialog()?.querySelector('h2')?.textContent?.trim() ?? null
const named = () =>
  [...(dialog()?.querySelectorAll('[data-test=work-folders-chat]') ?? [])].map((li) =>
    li.textContent?.trim(),
  )
const buttons = () =>
  [...(dialog()?.querySelectorAll('footer button') ?? [])].map((b) => b.textContent?.trim())
async function press(text: string) {
  const b = [...(dialog()?.querySelectorAll('button') ?? [])].find(
    (x) => x.textContent?.trim() === text,
  )
  if (!b) throw new Error(`no button "${text}"`)
  b.click()
  await settle()
}

describe('the question (V9)', () => {
  it("names this machine's chats in the folder or below it, the working ones marked", async () => {
    await chats([sessionOf('S9', { title: 'Far', cwd: '/w/p' })])
    const answer = confirmWorkFolders('local', ['/w/p'])
    await settle()
    expect(title()).toBe('2 chats work in this folder:')
    // In the order of the chat list, newest first.
    expect(named()).toEqual(['B', 'A (working now)'])
    expect(buttons()).toEqual(['Cancel', 'Continue'])
    await press('Continue')
    expect(await answer).toBe(true)
    expect(dialog()).toBeNull()
  })

  it('Cancel, or Escape, is no', async () => {
    await chats([])
    const first = confirmWorkFolders('local', ['/w/p'])
    await settle()
    await press('Cancel')
    expect(await first).toBe(false)

    const second = confirmWorkFolders('local', ['/w/p'])
    await settle()
    dialog()!.dispatchEvent(new Event('cancel', { cancelable: true }))
    await settle()
    expect(await second).toBe(false)
    expect(dialog()).toBeNull()
  })

  it('a folder above them asks too; one beside them does not', async () => {
    await chats([])
    const above = confirmWorkFolders('local', ['/w'])
    await settle()
    expect(title()).toBe('3 chats work in this folder:')
    await press('Cancel')
    expect(await above).toBe(false)

    expect(await confirmWorkFolders('local', ['/w/q2'])).toBe(true)
    expect(dialog()).toBeNull()
  })

  it('on Windows, whatever the case of the letters', async () => {
    await chats([sessionOf('S9', { title: 'Win', cwd: 'C:\\Work\\P' })], 'windows')
    const asked = confirmWorkFolders('m1', ['c:/work'])
    await settle()
    expect(title()).toBe('1 chat works in this folder:')
    expect(named()).toEqual(['Win'])
    await press('Continue')
    expect(await asked).toBe(true)
  })
})

describe('what asks it (V10)', () => {
  const JOBS = 'POST /api/files/jobs'
  const started = (op: 'copy' | 'move') => ({
    status: 200,
    body: {
      job: {
        id: 'J1',
        op,
        dest: '/w/p/other',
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
      },
    },
  })

  it("the tree's Delete asks about a chat's folder, and deletes nothing on Cancel", async () => {
    await chats([])
    await openMenu('/w/p/sub')
    await pick('Delete')
    expect(named()).toEqual(['B'])
    await press('Cancel')
    expect(sent('POST /api/files/delete')).toEqual([])
  })

  it('a cut folder pasted asks first; Cancel starts nothing, Continue starts it', async () => {
    await chats([])
    answer(JOBS, started('move'))
    await openMenu('/w/p/sub')
    await pick('Cut')
    await openMenu('/w/p/other')
    await pick('Paste')
    expect(named()).toEqual(['B'])
    await press('Cancel')
    expect(sent(JOBS)).toEqual([])

    await openMenu('/w/p/other')
    await pick('Paste')
    await press('Continue')
    expect(sent(JOBS)).toEqual([{ op: 'move', sources: ['/w/p/sub'], dest: '/w/p/other' }])
  })

  it('a folder dragged asks first too', async () => {
    await chats([])
    answer(JOBS, started('move'))
    const data = new Map<string, string>()
    const carried = {
      effectAllowed: '',
      get types() {
        return [...data.keys()]
      },
      setData: (t: string, v: string) => void data.set(t, v),
      getData: (t: string) => data.get(t) ?? '',
    }
    const fire = (path: string, type: string) => {
      const e = new MouseEvent(type, { bubbles: true, cancelable: true })
      Object.defineProperty(e, 'dataTransfer', { value: carried })
      rowOf(path).element.dispatchEvent(e)
    }
    fire('/w/p/sub', 'dragstart')
    fire('/w/p/other', 'dragover')
    fire('/w/p/other', 'drop')
    await settle()
    expect(named()).toEqual(['B'])
    await press('Continue')
    expect(sent(JOBS)).toEqual([{ op: 'move', sources: ['/w/p/sub'], dest: '/w/p/other' }])
  })

  it('a copy does not ask', async () => {
    await chats([])
    answer(JOBS, started('copy'))
    await openMenu('/w/p/sub')
    await pick('Copy')
    await openMenu('/w/p/other')
    await pick('Paste')
    expect(dialog()).toBeNull()
    expect(sent(JOBS)).toEqual([{ op: 'copy', sources: ['/w/p/sub'], dest: '/w/p/other' }])
  })
})
