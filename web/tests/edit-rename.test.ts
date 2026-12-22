// A file renamed to the path of a deleted one whose unsaved words are still in a tab (PRD-40), in
// the whole app: nobody's words go without a word, one tab is left and it shows what goes on.
import { undo, undoDepth } from '@codemirror/commands'
import { ChangeSet, Text } from '@codemirror/state'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetKeepalive } from '../src/files/edit/api'
import { resetDrafts } from '../src/files/edit/drafts'
import { type EditDoc, editOf, resetEdits } from '../src/files/edit/edits'
import { resetFileTabs } from '../src/files/fileTabs'
import { retargetPath } from '../src/files/manage'
import { activeTab, closeTab, openFile, tabKey, tabs, type Tab } from '../src/workspace/tabs'
import { type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import { viewOf } from './edit-view-helpers'
import { arrive, fakeBrowser, kept, wait } from './edit-windows-helpers'
import { answer, later, open, router, sessionOf, state, useFakeCore, wrapper } from './harness'

useFakeCore()

beforeEach(() => {
  fakeBrowser()
  resetKeepalive()
  resetFileTabs()
})
afterEach(() => {
  wrapper?.unmount()
  vi.useRealTimers()
})

const LINK = 'POST /api/files/link'
const code = (c: string) => ({ status: 200, body: { code: c } })
const file = (path: string): Tab => ({ kind: 'file', machine: 'local', path })
const docOf = (path: string) => editOf('local', path)!
const press = async (name: string) => {
  await wrapper.get(`[data-test=${name}]`).trigger('click')
  await arrive()
}
/** The files whose words are kept, and the words. */
const drafts = async () =>
  [...(await kept())].map(([key, row]) => [
    key.split(' ')[2],
    ChangeSet.fromJSON(row.changes).apply(Text.of(row.base!.split('\n'))).toString(),
  ])

interface Both {
  moved: FakeFile
  deleted: FakeFile
  /** Of the deleted one. */
  doc: EditDoc
}

/** `from` ("AAA") and `to` ("BBB") in tabs; `to` deleted while it had words, `BBB!`. */
async function deletedWithWords(from: string, to: string, shown: 'from' | 'to'): Promise<Both> {
  const moved = fakeFile(from, 'AAA')
  const deleted = fakeFile(to, 'BBB')
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', { status: 200, body: { items: [], state: {}, seq: 0 } })
  await open('/')
  await arrive()
  const order = shown === 'to' ? [from, to] : [to, from]
  for (const [i, path] of order.entries()) {
    answer(LINK, code(`c${i}`))
    openFile('local', path)
    await arrive()
  }
  const doc = docOf(to)
  deleted.remove()
  typeAtEnd(doc, '!')
  await wait(1000)
  expect(doc.notice).toEqual({ kind: 'deleted' })
  return { moved, deleted, doc }
}

async function rename(moved: FakeFile, from: string, to: string, path: string) {
  moved.move(path)
  answer(LINK, code('nn'))
  await retargetPath('local', from, to)
  await arrive()
  await wait(1000)
}

function oneTab(path: string) {
  expect(tabs.value).toEqual([file(path)])
  expect(activeTab.value).toEqual(file(path))
  expect(router.currentRoute.value.fullPath).toBe('/files/nn')
}
const shownText = () => viewOf(wrapper).state.doc.toString()

const ways: [string, string, string, string, string][] = [
  ['the file', '/w/a.txt', '/w/b.txt', '/w/a.txt', '/w/b.txt'],
  ['its folder', '/w/a/x.txt', '/w/b/x.txt', '/w/a', '/w/b'],
]
describe.each(ways)('renaming %s to the path of a deleted one with words', (_, A, B, from, to) => {
  it.each(['from', 'to'] as const)(
    'nothing unsaved in it: the words stay, of a file changed by others (shown: %s)',
    async (shown) => {
      const { moved, doc } = await deletedWithWords(A, B, shown)
      await rename(moved, from, to, B)
      oneTab(B)
      expect(docOf(B)).toBe(doc)
      expect(editOf('local', A)).toBeNull()
      expect(doc.notice).toEqual({ kind: 'changed' })
      expect(doc.stuck).toBe(true)
      expect(undoDepth(doc.state!)).toBe(1)
      expect(shownText()).toBe('BBB!')
      expect(await drafts()).toEqual([[B, 'BBB!']])
      expect(moved.text).toBe('AAA')
      expect((await doc.theirs()).text).toBe('AAA')
      await press('edit-keep-mine')
      expect(moved.text).toBe('BBB!')
      expect(await drafts()).toEqual([])
    },
  )

  it('words in it too: saved to where it is now, then the others stay', async () => {
    const { moved, doc } = await deletedWithWords(A, B, 'to')
    typeAtEnd(docOf(A), '?')
    await rename(moved, from, to, B)
    oneTab(B)
    expect(moved.text).toBe('AAA?')
    expect(docOf(B)).toBe(doc)
    expect(doc.notice).toEqual({ kind: 'changed' })
    expect(shownText()).toBe('BBB!')
    expect(await drafts()).toEqual([[B, 'BBB!']])
    await press('edit-use-theirs')
    expect(shownText()).toBe('AAA?')
    expect(await drafts()).toEqual([])
  })

  it('words in it that cannot be saved: those stay, there is no place for both', async () => {
    const { moved, doc } = await deletedWithWords(A, B, 'to')
    const other = docOf(A)
    moved.failSaves('DISK_FULL')
    typeAtEnd(other, '?')
    await wait(1000)
    await rename(moved, from, to, B)
    oneTab(B)
    expect(docOf(B)).toBe(other)
    expect(docOf(B)).not.toBe(doc)
    expect(other.notice?.kind).toBe('failed')
    expect(shownText()).toBe('AAA?')
    expect(await drafts()).toEqual([[B, 'AAA?']])
    moved.failSaves(null)
    await press('edit-try-again')
    expect(moved.text).toBe('AAA?')
  })

  it('the content it had before the words: saved as ever', async () => {
    const { moved, doc } = await deletedWithWords(A, B, 'to')
    moved.set('BBB')
    await rename(moved, from, to, B)
    oneTab(B)
    expect(docOf(B)).toBe(doc)
    expect(doc.notice).toBeNull()
    expect(moved.text).toBe('BBB!')
    expect(await drafts()).toEqual([])
    expect(undo(viewOf(wrapper))).toBe(true)
    expect(shownText()).toBe('BBB')
  })

  it.each(['its new address is asked for', 'its words are being saved'])(
    'its tab closed while %s: the deleted one keeps its tab and its words',
    async (when) => {
      for (const shown of ['from', 'to', 'another'] as const) {
        const { moved, doc } = await deletedWithWords(A, B, shown === 'from' ? 'from' : 'to')
        if (shown === 'another') {
          fakeFile('/w/c.txt', 'c')
          answer(LINK, code('c2'))
          openFile('local', '/w/c.txt')
          await arrive()
        }
        moved.move(B)
        const link = later()
        answer(LINK, link.reply)
        let release = () => {}
        if (when === 'its words are being saved') {
          typeAtEnd(docOf(A), '?')
          release = moved.holdSaves()
          link.give(code('nn'))
        }
        const done = retargetPath('local', from, to)
        await arrive()
        const closed = closeTab(tabKey(file(A)))
        await arrive()
        release()
        link.give(code('nn'))
        await done
        await arrive()
        await closed
        // Without events here, the watch hears that the file is there again this late.
        await wait(30_000)
        const others = shown === 'another' ? [file('/w/c.txt')] : []
        expect(tabs.value).toEqual([file(B), ...others])
        expect(activeTab.value).toEqual(tabs.value.at(-1))
        expect(docOf(B)).toBe(doc)
        expect(doc.notice).toEqual({ kind: 'changed' })
        expect(doc.text()).toBe('BBB!')
        expect(await drafts()).toEqual([[B, 'BBB!']])
        wrapper.unmount()
        resetDrafts()
        resetEdits()
        resetFileTabs()
        sessionStorage.clear()
        localStorage.clear()
        fakeBrowser()
      }
    },
  )

  it('no words in the deleted one: the file moved goes on', async () => {
    const { moved, doc } = await deletedWithWords(A, B, 'to')
    doc.discard()
    await arrive()
    const other = docOf(A)
    await rename(moved, from, to, B)
    oneTab(B)
    expect(docOf(B)).toBe(other)
    expect(other.notice).toBeNull()
    expect(shownText()).toBe('AAA')
    expect(await drafts()).toEqual([])
  })
})
