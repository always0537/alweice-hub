// What is around the files being edited (PRD-40), in the whole app: closing a tab whose words
// cannot be saved, the dots on the tabs, removing a machine, leaving the page, and going on while
// the Hub cannot be reached.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView } from '../src/api'
import { resetKeepalive } from '../src/files/edit/api'
import { resetDrafts, startEdits } from '../src/files/edit/drafts'
import { type EditDoc, editOf, openEdit } from '../src/files/edit/edits'
import { resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { closeTab, openFile, tabKey, tabs, type Tab } from '../src/workspace/tabs'
import { fakeFile, typeAtEnd } from './edit-helpers'
import { arrive, fakeBrowser, kept, wait } from './edit-windows-helpers'
import { box } from './file-tab-helpers'
import {
  answer,
  lastSocket,
  open as openApp,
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
const has = (name: string) => wrapper.find(`[data-test=${name}]`).exists()
const el = (name: string) => wrapper.get<HTMLElement>(`[data-test=${name}]`)
async function press(name: string) {
  await el(name).trigger('click')
  await arrive()
}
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
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R', machines: Object.fromEntries(machines.map(({ id }) => [id, `R${id}`])) },
  })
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
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.state',
      session: null,
      data: { ...m1(), state: 'offline' },
    })
    await arrive()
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
