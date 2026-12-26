// What is around the files being edited (PRD-40), in the whole app: closing a tab whose words
// cannot be saved, the dots on the tabs, removing a machine, leaving the page, and going on while
// the Hub cannot be reached.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { undo, undoDepth } from '@codemirror/commands'
import { nextTick, watch } from 'vue'
import { API_VERSION, type MachineView } from '../src/api'
import { resetKeepalive } from '../src/files/edit/api'
import { setKept } from '../src/files/edit/draftHooks'
import { resetDrafts, startEdits } from '../src/files/edit/drafts'
import { type EditDoc, editOf, openEdit, resetEdits } from '../src/files/edit/edits'
import { resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { lockNow, resetLock } from '../src/lock'
import { resetSession, session } from '../src/session'
import { resetSessions } from '../src/sessions'
import { texts } from '../src/texts'
import {
  closeTab,
  currentPart,
  moveTab,
  openFile,
  parts,
  showTab,
  tabKey,
  tabs,
  type Tab,
} from '../src/workspace/tabs'
import { type FakeFile, fakeFile, typeAtEnd } from './edit-helpers'
import { button, contentOf, inEditor, rowsOf, viewOf } from './edit-view-helpers'
import { arrive, fakeBrowser, kept, wait } from './edit-windows-helpers'
import { box, serve } from './file-tab-helpers'
import {
  answer,
  error,
  lastSocket,
  later as replyLater,
  open as openApp,
  openSection,
  router,
  sessionOf,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const A = '/w/a.txt'
const B = '/w/b.txt'

beforeEach(() => {
  fakeBrowser()
  resetKeepalive()
  resetFileTabs()
  resetTextPrefs()
})
afterEach(() => {
  wrapper?.unmount()
  resetDrafts()
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
})

let codes = 0
let seq = 0
const has = (name: string) => wrapper.find(`[data-test=${name}]`).exists()
const el = (name: string) => wrapper.get<HTMLElement>(`[data-test=${name}]`)
async function press(name: string) {
  await el(name).trigger('click')
  await arrive()
}
/** The user types at the end of the editor shown. */
function typeIn(insert: string) {
  const view = viewOf(wrapper)
  view.dispatch({ changes: { from: view.state.doc.length, insert }, userEvent: 'input.type' })
}
const textIn = () => viewOf(wrapper).state.doc.toString()
const fileTab = (path: string, machine = 'local'): Tab => ({ kind: 'file', machine, path })
const paths = () => tabs.value.flatMap((t) => (t.kind === 'file' ? [t.path] : []))
/** What holds the tab of `path` in the bar: its name and its ×. */
const barItem = (path: string, m = 'local') =>
  wrapper
    .findAll('[data-test=tab-bar] [data-test=tab]')
    .find((b) => b.attributes('data-key') === tabKey(fileTab(path, m)))!
    .element.parentElement!
const closer = (path: string, m = 'local') =>
  barItem(path, m).querySelector<HTMLElement>('[data-test=tab-close]')!

const m1 = (over: Partial<MachineView> = {}) => box({ features: ['files', 'files-edit'], ...over })

function machinesAnswer(...machines: MachineView[]) {
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const { id } of machines) {
    answer(`GET /api/machines/${id}/api/sessions`, {
      status: 200,
      body: { sessions: [], seq: 0, run: `R${id}` },
    })
    answer(`GET /api/machines/${id}/api/agents`, { status: 200, body: { agents: [] } })
  }
}

/** Signed in on S1, with the events coming; `machines` besides this one. */
async function start(...machines: MachineView[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', {
    status: 200,
    body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' },
  })
  answer('GET /api/sessions/S1/items', 'pending')
  machinesAnswer(...machines)
  await openApp('/sessions/S1')
  await arrive()
  connected(...machines.map(({ id }) => id))
  await arrive()
}

/** The events come. */
function connected(...ids: string[]) {
  seq = 0
  const others = ids.filter((id) => id !== 'local').map((id) => [id, `R${id}`])
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(others) },
  })
}

/** An event of the Hub. */
async function say(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await arrive()
}

/** Unlocks the page; file `path` of machine `m` is the tab it was on. */
async function unlock(path = A, m = 'local') {
  answer('POST /api/files/link/resolve', { status: 200, body: { machine: m, path } })
  answer('GET /api/auth/state', state(true, true))
  answer('POST /api/unlock', { status: 204 })
  await el('lock-password').setValue('pw')
  await wrapper.get('[data-test=lock-screen] form').trigger('submit')
  await arrive()
}

/** Opens `path` in a tab and for editing. */
async function openTab(path: string, m = 'local'): Promise<EditDoc> {
  answer('POST /api/files/link', { status: 200, body: { code: `c${++codes}` } })
  openFile(m, path)
  await arrive()
  const doc = openEdit(m, path)
  await arrive()
  return doc
}

/** Loads the page again on the tab of `path`, in the same window. */
async function reload(path = A, m = 'local', until = 1000) {
  const at = router.currentRoute.value.fullPath
  wrapper.unmount()
  resetDrafts()
  resetEdits()
  resetFileTabs()
  resetSession()
  resetSessions()
  resetLock()
  answer('POST /api/files/link/resolve', { status: 200, body: { machine: m, path } })
  await openApp(at)
  // The other windows have a while to say that they are there.
  await wait(until)
  connected(m)
  await arrive()
}

describe('closing a tab', () => {
  it('saves at once, and does not ask when that works (V2)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    const release = file.holdSaves()
    closer(A).click()
    await arrive()
    expect(file.saves).toHaveLength(1)
    // The tab stays until it is known, with nothing said.
    expect(paths()).toEqual([A])
    expect(has('close-question')).toBe(false)
    // Typed meanwhile: that goes to the disk too.
    typeAtEnd(doc, 'd')
    release()
    await arrive()
    expect(has('close-question')).toBe(false)
    expect(paths()).toEqual([])
    expect(file.text).toBe('abcd')
    expect(router.currentRoute.value.fullPath).toBe('/sessions/S1')
  })

  it('asks when it cannot be saved: offline, changed by others, refused (V3)', async () => {
    const ways: ((file: ReturnType<typeof fakeFile>) => void)[] = [
      (file) => file.set('theirs'),
      (file) => file.failSaves('DISK_FULL'),
      (file) => file.loseSaves('unwritten'),
    ]
    await start(m1())
    for (const [i, spoil] of ways.entries()) {
      const path = `/w/${i}.txt`
      const file = fakeFile(path, 'ab')
      const doc = await openTab(path)
      typeAtEnd(doc, 'c')
      spoil(file)
      closer(path).click()
      await arrive()
      const dialog = el('close-question')
      expect(dialog.get('h2').text()).toBe(
        `${i}.txt has changes that can't be saved. Close it anyway?`,
      )
      expect(dialog.findAll('footer button').map((b) => b.text())).toEqual(['Discard', 'Cancel'])
      expect(document.activeElement).toBe(el('close-cancel').element)
      expect(paths()).toEqual([path])
      await press('close-discard')
      expect(paths()).toEqual([])
      answer('GET /api/auth/state', state(true, true))
      await wait(5000)
    }

    fakeFile(A, 'ab', {}, 'm1')
    const doc = await openTab(A, 'm1')
    await say('machine.state', m1({ state: 'offline' }))
    typeAtEnd(doc, 'c')
    closer(A, 'm1').click()
    await arrive()
    expect(el('close-question').get('h2').text()).toContain("a.txt has changes that can't be saved.")
    expect(paths()).toEqual([A])
  })

  it('Cancel, Escape and a click outside keep the tab and its words (V4)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    file.failSaves('DISK_FULL')
    const ways = [
      () => el('close-cancel').trigger('click'),
      () => el('close-question').trigger('cancel'),
      () => el('close-question').trigger('click'),
    ]
    for (const cancel of ways) {
      closer(A).focus()
      closer(A).click()
      await arrive()
      expect(has('close-question')).toBe(true)
      await cancel()
      await arrive()
      expect(has('close-question')).toBe(false)
      expect(paths()).toEqual([A])
      expect(doc.text()).toBe('abc')
      expect(document.activeElement).toBe(closer(A))
    }
  })

  it('Discard closes it and leaves nothing: opened again, it is what the disk has (V4)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    await startEdits()
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    file.failSaves('DISK_FULL')
    await wait(1000)
    expect((await kept()).size).toBe(1)
    closer(A).focus()
    closer(A).click()
    await arrive()
    await press('close-discard')
    expect(paths()).toEqual([])
    expect(editOf('local', A)).toBeNull()
    expect((await kept()).size).toBe(0)
    // The tab next to it has the focus once the address is there.
    expect(router.currentRoute.value.fullPath).toBe('/sessions/S1')
    expect(document.activeElement?.getAttribute('aria-current')).toBe('page')
    file.failSaves(null)
    expect((await openTab(A)).text()).toBe('ab')
  })

  it('asks about words that wait, unseen, for a long file to be read', async () => {
    // Too long to be kept with the first words, for 3 seconds.
    fakeFile(A, 'a'.repeat(1024 * 1024 + 1), {}, 'm1')
    await start(m1())
    await openTab(A, 'm1')
    await say('machine.state', m1({ state: 'offline' }))
    typeIn('c')
    await wait(1000)
    machinesAnswer(m1({ state: 'offline' }))
    await reload(A, 'm1')
    expect(editOf('m1', A)).toMatchObject({ phase: 'loading', state: null, stuck: true })
    closer(A, 'm1').click()
    await arrive()
    expect(has('close-question')).toBe(true)
    await press('close-cancel')
    expect(paths()).toEqual([A])
    expect((await kept()).size).toBe(1)

    await say('machine.state', m1())
    expect(textIn().endsWith('ac')).toBe(true)
    expect(editOf('m1', A)!.stuck).toBe(false)
  })

  it('right after loading the page, waits for the words kept to be found', async () => {
    const file = fakeFile(A, 'ab')
    file.failSaves('DISK_FULL')
    await start()
    await openTab(A)
    typeIn('c')
    await wait(1000)
    // The other windows were not given their time to answer yet.
    await reload(A, 'local', 0)
    closer(A).click()
    await arrive()
    expect(paths()).toEqual([A])
    await wait(1000)
    expect(has('close-question')).toBe(true)
    await press('close-cancel')
    expect(textIn()).toBe('abc')
    expect((await kept()).size).toBe(1)
  })

  it('asks when the Hub of its machine cannot edit any more', async () => {
    const file = fakeFile(A, 'ab', {}, 'm1')
    file.failSaves('DISK_FULL')
    await start(m1())
    await openTab(A, 'm1')
    typeIn('c')
    await wait(1000)
    machinesAnswer(m1({ features: ['files'] }))
    await reload(A, 'm1')
    expect(editOf('m1', A)).toMatchObject({ readonly: 'outdated', state: null, stuck: true })
    closer(A, 'm1').click()
    await arrive()
    expect(has('close-question')).toBe(true)
    await press('close-cancel')
    expect((await kept()).size).toBe(1)
    // Updated: the words are there again.
    await say('machine.state', m1())
    expect(textIn()).toBe('abc')

    machinesAnswer(m1({ features: ['files'] }))
    await reload(A, 'm1')
    closer(A, 'm1').click()
    await arrive()
    await press('close-discard')
    expect(paths()).toEqual([])
    expect((await kept()).size).toBe(0)
  })

  it('does not ask about them when the file is just being read', async () => {
    const file = fakeFile(A, 'a'.repeat(1024 * 1024 + 1))
    file.failSaves('DISK_FULL')
    await start()
    await openTab(A)
    typeIn('c')
    await wait(1000)
    file.failSaves(null)
    const release = file.holdReads()
    await reload()
    expect(editOf('local', A)).toMatchObject({ phase: 'loading', stuck: false })
    closer(A).click()
    await arrive()
    expect(has('close-question')).toBe(false)
    expect(paths()).toEqual([A])
    release()
    await arrive()
    expect(has('close-question')).toBe(false)
    expect(paths()).toEqual([])
    expect(file.text.endsWith('ac')).toBe(true)
  })

  it('from the list of tabs: the list stays, and Cancel goes back into it (V4)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    file.failSaves('DISK_FULL')
    await press('all-tabs')
    const row = wrapper.findAll<HTMLElement>('[data-test=tab-bar] [data-test=tab-list-close]')[1]!
    row.element.focus()
    row.element.click()
    await arrive()
    expect(has('close-question')).toBe(true)
    await press('close-cancel')
    expect(el('all-tabs').attributes('aria-expanded')).toBe('true')
    expect(document.activeElement).toBe(row.element)
    expect(paths()).toEqual([A])
  })

  it('the user went to another tab meanwhile: the address stays there', async () => {
    const file = fakeFile(A, 'ab')
    fakeFile(B, 'b')
    await start()
    await openTab(B)
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    const release = file.holdSaves()
    void closeTab(tabKey(fileTab(A)))
    openFile('local', B)
    await arrive()
    const there = router.currentRoute.value.fullPath
    release()
    await arrive()
    expect(paths()).toEqual([B])
    expect(router.currentRoute.value.fullPath).toBe(there)
  })
})

describe('the dots on the tabs', () => {
  const dotIn = (root: ParentNode) => root.querySelector<HTMLElement>('[data-test=tab-dot]')
  const isOn = (root: ParentNode) => !dotIn(root)!.classList.contains('invisible')
  const row = (n: number) =>
    wrapper.findAll<HTMLElement>('[data-test=narrow-bar] [data-test=tab-list-item]')[n]!.element

  it('come when words cannot be saved and go once they are, not while typing (V5)', async () => {
    const file = fakeFile(A, 'ab')
    fakeFile(B, 'b')
    await start()
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    await arrive()
    expect(doc.status).toBe('saving')
    expect(isOn(barItem(A))).toBe(false)
    file.failSaves('DISK_FULL')
    await wait(1000)
    expect(isOn(barItem(A))).toBe(true)
    await openTab(B)
    expect(isOn(barItem(A))).toBe(true)
    expect(isOn(barItem(B))).toBe(false)
    file.failSaves(null)
    await doc.retry()
    await arrive()
    expect(isOn(barItem(A))).toBe(false)

    file.set('theirs')
    typeAtEnd(doc, 'd')
    await wait(1000)
    expect(isOn(barItem(A))).toBe(true)
    doc.discard()
    await arrive()
    expect(isOn(barItem(A))).toBe(false)
  })

  it('keep their place, outside the name cut short, and show in the list and on its button (V6)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    const doc = await openTab(A)
    const session = wrapper.findAll('[data-test=tab-bar] [data-test=tab]')[0]!.element
    expect(dotIn(session)).toBeNull()
    expect(dotIn(row(0))).toBeNull()
    const dot = dotIn(barItem(A))!
    const title = barItem(A).querySelector('[data-test=tab-title]')!
    expect(title.nextElementSibling).toBe(dot)
    expect(title.contains(dot)).toBe(false)
    const count = el('tab-count')
    expect(count.attributes('aria-label')).toBe('2 tabs')
    expect(dotIn(count.element)).toBeNull()

    typeAtEnd(doc, 'c')
    file.failSaves('DISK_FULL')
    await wait(1000)
    expect(dotIn(barItem(A))).toBe(dot)
    expect(isOn(barItem(A))).toBe(true)
    expect(dot.getAttribute('role')).toBe('img')
    expect(dot.getAttribute('aria-label')).toBe('Not saved')
    expect(isOn(row(1))).toBe(true)
    expect(isOn(count.element)).toBe(true)
    expect(count.attributes('aria-label')).toBe('2 tabs · Not saved')
  })
})

describe('unsaved words about to be lost', () => {
  it('removing their machine deletes them, without asking again (V7)', async () => {
    const file = fakeFile(A, 'ab', {}, 'm1')
    file.failSaves('DISK_FULL')
    await start(m1())
    await startEdits()
    const doc = await openTab(A, 'm1')
    typeAtEnd(doc, 'c')
    await wait(1000)
    expect((await kept()).size).toBe(1)
    await openSection('machines')
    await press('machine-remove')
    expect(el('machine-remove-unsaved').text()).toBe(
      'Unsaved text in 1 file on this machine will be deleted.',
    )
    answer('DELETE /api/machines/m1', { status: 204 })
    await press('machine-confirm-remove')
    await say('machine.removed', { id: 'm1', name: 'box' })
    expect(paths()).toEqual([])
    expect(has('close-question')).toBe(false)
    expect(editOf('m1', A)).toBeNull()
    expect((await kept()).size).toBe(0)
  })

  it('leaving the page is asked about only when the browser cannot keep them (V8)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    const leaves = () => {
      const e = new Event('beforeunload', { cancelable: true })
      window.dispatchEvent(e)
      return !e.defaultPrevented
    }
    expect(leaves()).toBe(true)
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    expect(leaves()).toBe(true)
    file.failSaves('DISK_FULL')
    await wait(1000)
    expect(doc.notice?.kind).toBe('failed')
    expect(leaves()).toBe(true)
    setKept('local', A, false)
    expect(doc.notice?.kind).toBe('cannot-keep')
    expect(leaves()).toBe(false)
    file.failSaves(null)
    await doc.retry()
    expect(leaves()).toBe(true)
  })
})

describe('the Hub cannot be reached', () => {
  /** Nothing answers any more, and a request that shows it to the whole page was made. */
  async function hubGone(...files: FakeFile[]) {
    for (const file of files) file.loseSaves('unwritten')
    answer('GET /api/auth/state', 'network-error')
    lastSocket().serverClose(1006)
    session.phase = 'unreachable'
    await arrive()
  }
  async function hubBack(auth = state(true, true), ...files: FakeFile[]) {
    for (const file of files) file.loseSaves(null)
    answer('GET /api/auth/state', auth)
    await wait(5000)
  }

  it('a file being edited stays, can be typed into, and is saved once it is back (V10)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    const doc = await openTab(A)
    const tab = el('file-tab').element
    const content = contentOf(wrapper)
    const view = viewOf(wrapper)
    view.focus()
    view.dispatch({ selection: { anchor: 1 } })
    const phases: string[] = []
    const stop = watch(
      () => session.phase,
      (phase) => phases.push(phase),
      { flush: 'sync' },
    )
    lastSocket().serverClose(1006)
    await arrive()
    expect(has('reconnecting')).toBe(true)
    await hubGone(file)
    expect(el('file-tab').element).toBe(tab)
    expect(doc.notice).toEqual({ kind: 'no-hub' })
    expect(has('unreachable')).toBe(false)
    expect(has('reconnecting')).toBe(false)
    expect(rowsOf(wrapper)).toEqual([[texts.editNoHub]])
    typeIn('c')
    await wait(1000)
    expect(doc.status).toBe('not-saved')
    expect(el('edit-status').text()).toBe('Not saved')
    await wait(5000)
    expect(el('file-tab').element).toBe(tab)
    expect(contentOf(wrapper)).toBe(content)

    await hubBack(state(true, true), file)
    stop()
    expect(phases).toEqual(['unreachable', 'ready'])
    expect(file.text).toBe('abc')
    expect(doc).toMatchObject({ status: 'saved', notice: null, stuck: false })
    expect(undoDepth(doc.state!)).toBe(1)
    expect(el('file-tab').element).toBe(tab)
    expect(contentOf(wrapper)).toBe(content)
    expect(viewOf(wrapper).state.selection.main.head).toBe(1)
    expect(inEditor(wrapper)).toBe(true)
    expect(has('edit-bar')).toBe(false)
  })

  it('the line above the tabs is back on a file that says nothing itself (V10)', async () => {
    const file = fakeFile(A, 'ab')
    fakeFile(B, 'b')
    await start()
    const doc = await openTab(A)
    typeAtEnd(doc, 'c')
    file.loseSaves('unwritten')
    answer('GET /api/auth/state', 'network-error')
    lastSocket().serverClose(1006)
    await wait(1000)
    // Only the save failed, and it does not take the whole page away.
    expect(session.phase).toBe('ready')
    expect(doc.notice).toEqual({ kind: 'no-hub' })
    expect(has('reconnecting')).toBe(false)
    await openTab(B)
    expect(has('reconnecting')).toBe(true)
  })

  it('any other tab gives way to the whole page, which goes on by itself (V11)', async () => {
    const file = fakeFile(A, 'ab')
    serve('/w/b.bin', new Uint8Array(4), { kind: 'binary' })
    await start()
    answer('POST /api/files/link', { status: 200, body: { code: 'bin' } })
    openFile('local', '/w/b.bin')
    await arrive()
    expect(editOf('local', '/w/b.bin')).toBeNull()
    const doc = await openTab(A)
    await hubGone(file)
    typeAtEnd(doc, 'c')
    expect(has('unreachable')).toBe(false)
    for (const [at, shown] of [
      ['/sessions/S1', 'conversation'],
      ['/files/bin', 'other-viewer'],
    ] as const) {
      await router.push(at)
      await arrive()
      expect(el('unreachable').text()).toContain("Can't reach")
      expect(el('unreachable').get('button').text()).toBe('Retry')
      await hubBack(state(true, true), file)
      expect(has('unreachable')).toBe(false)
      expect(has(shown)).toBe(true)
      expect(file.text).toBe('abc')
      await hubGone(file)
    }
  })

  describe.each([
    ['not open before', false],
    ['open already', true],
  ])('a file %s picked, and the Hub does not answer for its address', (_, wasOpen) => {
    /** On `A` with `ab`, `B` in a tab whose code is forgotten when it was open. */
    async function onText() {
      const file = fakeFile(A, 'ab')
      fakeFile(B, 'other')
      await start()
      if (wasOpen) {
        answer('POST /api/files/link', error(403, 'NO', 'no'))
        openFile('local', B)
        await arrive()
      }
      const doc = await openTab(A)
      answer('POST /api/files/link', 'network-error')
      return { file, doc }
    }
    const expectText = (doc: EditDoc, text: string) => {
      expect(paths()).toEqual(wasOpen ? [B, A] : [A])
      expect(has('unreachable')).toBe(false)
      expect(textIn()).toBe(text)
      typeIn('d')
      expect(doc.text()).toContain('d')
    }

    it('known before: the text never leaves the screen (PRD42-S1 V33)', async () => {
      const { file, doc } = await onText()
      await hubGone(file)
      typeIn('c')
      const typed = doc.text()
      expect(typed).toHaveLength(3)
      const content = contentOf(wrapper)
      openFile('local', B)
      expect(paths()).toEqual(wasOpen ? [B, A] : [A])
      await arrive()
      expect(contentOf(wrapper)).toBe(content)
      expectText(doc, typed)
    })

    it('found out by that: back on the text (PRD42-S1 V33)', async () => {
      const { file, doc } = await onText()
      typeAtEnd(doc, 'c')
      file.loseSaves('unwritten')
      answer('GET /api/auth/state', 'network-error')
      openFile('local', B)
      expect(paths()).toHaveLength(2)
      await arrive()
      expect(session.phase).toBe('unreachable')
      expectText(doc, 'abc')
    })
  })

  it('picked twice, or another one after it, before that is found out: back on the text', async () => {
    fakeFile(A, 'ab')
    fakeFile(B, 'other')
    // Never read: nothing is known of it but its name.
    answer('GET /api/files/content?path=%2Fw%2Fc.bin&offset=0', 'pending')
    await start()
    await openTab(A)
    for (const second of [B, '/w/c.bin']) {
      session.phase = 'ready'
      answer('POST /api/files/link', 'network-error')
      openFile('local', B)
      openFile('local', second)
      await arrive()
      expect(paths()).toEqual([A])
      expect(textIn()).toBe('ab')
      expect(has('unreachable')).toBe(false)
    }
  })

  it('a text left for good before is not gone back to', async () => {
    fakeFile(A, 'ab')
    fakeFile(B, 'other')
    fakeFile('/w/c.txt', 'third')
    await start()
    await openTab(A)
    answer('POST /api/files/link', 'pending')
    openFile('local', B)
    await arrive()
    router.back()
    await arrive()
    expect(has('conversation')).toBe(true)
    answer('POST /api/files/link', 'network-error')
    openFile('local', '/w/c.txt')
    await arrive()
    expect(paths()).toEqual(['/w/c.txt', A, B])
    session.phase = 'ready'
    await arrive()
    expect(textIn()).toBe('third')
  })

  it('back from another part, that part shows what it did', async () => {
    fakeFile(A, 'ab')
    fakeFile(B, 'other')
    await start()
    answer('POST /api/files/link', error(403, 'NO', 'no'))
    openFile('local', B)
    await arrive()
    await openTab(A)
    const key = tabKey({ kind: 'file', machine: 'local', path: A })
    moveTab(key, { part: currentPart.value, side: 'right' })
    showTab(tabKey({ kind: 'session', machine: 'local', id: 'S1' }))
    showTab(key)
    await arrive()
    const before = parts.value
    expect(before.map((p) => p.active?.kind)).toEqual(['session', 'file'])
    answer('POST /api/files/link', 'network-error')
    openFile('local', B)
    await arrive()
    expect(parts.value).toEqual(before)
    expect(currentPart.value).toBe(before[1]!.id)
  })

  it('words typed into the file picked before it is found out are not lost', async () => {
    fakeFile(A, 'ab')
    fakeFile(B, 'other')
    await start()
    await openTab(A)
    const code = replyLater()
    answer('POST /api/files/link', code.reply)
    openFile('local', B)
    await arrive()
    typeIn('x')
    code.give({ status: 500 })
    await arrive()
    expect(textIn()).toBe('ab')
    expect(paths()).toEqual([A, B])
    expect(editOf('local', B)!.text()).toContain('x')
  })

  it('answering again by then, the file picked opens', async () => {
    const file = fakeFile(A, 'ab')
    fakeFile(B, 'other')
    await start()
    await openTab(A)
    await hubGone(file)
    answer('POST /api/files/link', { status: 200, body: { code: 'cb' } })
    openFile('local', B)
    await arrive()
    expect(paths()).toEqual([A, B])
    expect(router.currentRoute.value.fullPath).toBe('/files/cb')
  })

  it('refused, not unreachable: the file picked shows all the same', async () => {
    fakeFile(A, 'ab')
    fakeFile(B, 'other')
    await start()
    await openTab(A)
    answer('POST /api/files/link', error(403, 'NO', 'no'))
    openFile('local', B)
    await arrive()
    expect(paths()).toEqual([A, B])
    expect(textIn()).toBe('other')
  })

  it('it was started again and wants the password: locked, and saved after that (V12)', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    const doc = await openTab(A)
    await hubGone(file)
    typeAtEnd(doc, 'c')
    await wait(1000)
    await hubBack(state(true, true, API_VERSION, { locked: true }), file)
    expect(has('lock-screen')).toBe(true)
    expect(has('file-tab')).toBe(false)
    expect(document.body.textContent).not.toContain('abc')
    expect(file.text).toBe('ab')
    await unlock()
    expect(has('file-tab')).toBe(true)
    expect(doc.text()).toBe('abc')
    expect(file.text).toBe('abc')
  })
})

/** The watch says that file `path` of this machine changed. */
const heard = (path = A) => say('files.changed', { paths: [path] })

describe('a file in its tab', () => {
  it('Markdown is laid out first, an empty one in the editor; both show the state (V14)', async () => {
    const MD = '/w/a.md'
    const file = fakeFile(MD, '# Hi')
    fakeFile('/w/empty.md', '')
    await start()
    await openTab(MD)
    expect(el('markdown-body').get('h1').text()).toBe('Hi')
    await press('mode-edit')
    expect(has('markdown-body')).toBe(false)
    typeIn('!')
    file.failSaves('DISK_FULL')
    await wait(1000)
    for (const mode of ['mode-view', 'mode-edit', 'mode-view']) {
      await press(mode)
      expect(has('markdown-body')).toBe(mode === 'mode-view')
      expect(has('text-editor')).toBe(mode === 'mode-edit')
      expect(el('edit-status').text()).toBe('Not saved')
      expect(el('edit-bar').attributes('data-kind')).toBe('failed')
    }
    expect(el('markdown-body').get('h1').text()).toBe('Hi!')

    await openTab('/w/empty.md')
    expect(has('text-editor')).toBe(true)
    typeIn('x')
    await arrive()
    expect(has('text-editor')).toBe(true)
  })

  it('an html file viewed is what the editor has, back and forth (V14)', async () => {
    const HTML = '/w/a.html'
    fakeFile(HTML, '<p>')
    const url = `/files-view/${'a'.repeat(32)}/w/a.html`
    answer('POST /api/files/view-token', {
      status: 200,
      body: { token: 'a'.repeat(32), url, expiresIn: 120 },
    })
    answer(`PUT /api/files/view-text?token=${'a'.repeat(32)}`, { status: 204 })
    await start()
    await openTab(HTML)
    expect(el('html-frame').attributes('src')).toBe(url)
    await press('mode-edit')
    expect(textIn()).toBe('<p>')
    await press('mode-view')
    expect(has('html-frame')).toBe(true)
  })

  it('Compare takes the middle until it is settled or left, then the mode is back (V18)', async () => {
    const MD = '/w/a.md'
    const file = fakeFile(MD, 'mine')
    await start()
    const doc = await openTab(MD)
    await press('mode-edit')
    typeIn('!')
    file.set('theirs')
    await heard(MD)
    await press('edit-compare')
    expect(has('compare-view')).toBe(true)
    expect(has('text-editor')).toBe(false)
    await press('edit-back')
    expect(has('compare-view')).toBe(false)
    expect(textIn()).toBe('mine!')
    await press('mode-view')
    await press('edit-compare')
    expect(has('markdown-body')).toBe(false)
    await press('edit-use-theirs')
    expect(has('compare-view')).toBe(false)
    expect(el('markdown-body').text()).toBe('theirs')
    expect(doc.stuck).toBe(false)
  })

  const later = {
    'as it was opened': async () => {},
    'after unlocking': async () => {
      lockNow()
      await arrive()
      await unlock(A, 'm1')
    },
    'back from its draft': () => reload(A, 'm1'),
  }
  describe.each(Object.entries(later))('one notice, %s (V19)', (_, goOn) => {
    /** Another machine's file with words that cannot be saved, or with none. */
    async function shown(words: boolean) {
      const file = fakeFile(A, 'ab', {}, 'm1')
      await start(m1())
      await openTab(A, 'm1')
      typeIn('c')
      file.failSaves('DISK_FULL')
      await wait(1000)
      await goOn()
      if (!words) {
        file.failSaves(null)
        await editOf('m1', A)!.retry()
        await arrive()
      }
      expect(textIn()).toBe('abc')
      return file
    }
    const notices = () => ['edit-bar', 'file-offline', 'file-gone'].filter(has)
    const dim = () => wrapper.find('[data-test=file-tab] .opacity-60').exists()
    const offline = async () => {
      await say('machine.state', m1({ state: 'offline' }))
    }
    const gone = async (file: FakeFile) => {
      file.remove()
      // Every path is looked at that often.
      await wait(30_000)
    }

    it('unsaved words, offline and deleted: the bar alone, not dimmed', async () => {
      const file = await shown(true)
      await gone(file)
      expect(notices()).toEqual(['edit-bar'])
      expect(el('edit-bar').attributes('data-kind')).toBe('deleted')
      expect(dim()).toBe(false)
      await offline()
      expect(notices()).toEqual(['edit-bar'])
      expect(el('edit-bar').attributes('data-kind')).toBe('offline')
      expect(dim()).toBe(false)
      expect(textIn()).toBe('abc')
    })

    it('nothing unsaved, offline: the line there was, dimmed', async () => {
      await shown(false)
      expect(notices()).toEqual([])
      await offline()
      expect(notices()).toEqual(['file-offline'])
      expect(el('file-offline').text()).toBe('box is offline. This may be out of date.')
      expect(dim()).toBe(true)
      expect(textIn()).toBe('abc')
      await say('machine.state', m1())
      expect(notices()).toEqual([])
      expect(dim()).toBe(false)
    })

    it('nothing unsaved, deleted: the line there was, dimmed, with no buttons', async () => {
      const file = await shown(false)
      await gone(file)
      expect(notices()).toEqual(['file-gone'])
      expect(el('file-gone').find('button').exists()).toBe(false)
      expect(dim()).toBe(true)
    })

    it('Discard on a file deleted: the tab stays, and shows what comes there (V20)', async () => {
      const file = await shown(true)
      await gone(file)
      await press('edit-discard')
      expect(paths()).toEqual([A])
      expect(notices()).toEqual(['file-gone'])
      expect(el('file-gone').text()).toBe('This file is no longer here.')
      file.set('new')
      await wait(30_000)
      expect(notices()).toEqual([])
      expect(textIn()).toBe('new')
    })
  })

  it('deleted and saved again: nothing says that it is gone', async () => {
    const file = fakeFile(A, 'ab')
    await start()
    await openTab(A)
    typeIn('c')
    file.remove()
    await heard()
    expect(el('edit-bar').attributes('data-kind')).toBe('deleted')
    const seen: boolean[] = []
    const stop = watch(
      () => editOf('local', A)!.notice,
      async () => {
        await nextTick()
        seen.push(has('file-gone'))
      },
      { flush: 'post' },
    )
    await press('edit-save-again')
    stop()
    expect(file.text).toBe('abc')
    expect(seen).not.toContain(true)
    expect(has('file-gone')).toBe(false)
    expect(wrapper.find('[data-test=file-tab] .opacity-60').exists()).toBe(false)
  })

  it('after unlocking nothing says the machine is offline before that is known', async () => {
    fakeFile(A, 'ab', {}, 'm1')
    await start(m1())
    await openTab(A, 'm1')
    lockNow()
    await arrive()
    const list = replyLater()
    answer('GET /api/machines', list.reply)
    await unlock(A, 'm1')
    expect(textIn()).toBe('ab')
    expect(has('file-offline')).toBe(false)
    list.give({ status: 200, body: { machines: [m1({ state: 'offline' })], configHosts: [] } })
    await arrive()
    expect(has('file-offline')).toBe(true)
  })

  it('loaded again with its machine offline: the words are there, not saved (V21)', async () => {
    fakeFile(A, 'ab', {}, 'm1')
    await start(m1())
    await openTab(A, 'm1')
    await say('machine.state', m1({ state: 'offline' }))
    typeIn('c')
    await wait(1000)
    machinesAnswer(m1({ state: 'offline' }))
    await reload(A, 'm1')
    expect(has('edit-frame')).toBe(true)
    expect(textIn()).toBe('abc')
    expect(el('edit-status').text()).toBe('Not saved')
    expect(el('edit-bar').attributes('data-kind')).toBe('offline')
  })

  it('loaded again: what the disk has is never shown before the words (V21)', async () => {
    const file = fakeFile(A, 'ab')
    file.failSaves('DISK_FULL')
    await start()
    await openTab(A)
    typeIn('c')
    await wait(1000)
    const seen: string[] = []
    const watching = setInterval(() => {
      if (has('text-editor')) seen.push(textIn())
    }, 1)
    await reload()
    clearInterval(watching)
    expect(new Set(seen)).toEqual(new Set(['abc']))
  })

  it('locked it is not on the page; unlocked, what was typed can be undone (V22)', async () => {
    fakeFile(A, 'ab')
    await start()
    const doc = await openTab(A)
    typeIn('secret')
    lockNow()
    await arrive()
    expect(has('lock-screen')).toBe(true)
    expect(has('file-tab')).toBe(false)
    expect(has('text-editor')).toBe(false)
    await unlock()
    expect(textIn()).toBe('absecret')
    expect(undo(viewOf(wrapper))).toBe(true)
    expect(doc.text()).toBe('ab')
  })

  it('compared while locked: read again once its machine is known (V27)', async () => {
    const file = fakeFile(A, 'ab', {}, 'm1')
    await start(m1())
    await openTab(A, 'm1')
    typeIn('c')
    file.set('theirs')
    await wait(30_000)
    await press('edit-compare')
    expect(has('compare-sides')).toBe(true)
    lockNow()
    await arrive()
    const list = replyLater()
    answer('GET /api/machines', list.reply)
    await unlock(A, 'm1')
    expect(has('compare-view')).toBe(true)
    expect(has('compare-sides')).toBe(false)
    expect(has('compare-error')).toBe(false)
    list.give({ status: 200, body: { machines: [m1()], configHosts: [] } })
    await arrive()
    expect(has('compare-sides')).toBe(true)
    expect(has('compare-error')).toBe(false)

    // Really not readable: told, and not tried again and again.
    file.failReads('PERMISSION_DENIED', 403)
    lockNow()
    await arrive()
    machinesAnswer(m1())
    await unlock(A, 'm1')
    expect(el('compare-error').text()).toBe('Cannot read this file.')
    expect(button(wrapper, 'compare-retry').textContent).toContain('Retry')
    const reads = file.reads.length
    await wait(5000)
    expect(file.reads.length).toBe(reads)
  })
})
