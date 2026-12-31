import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, nextTick, ref } from 'vue'
import { askConflicts, resetConflicts } from '../src/files/conflicts'
import { openFolderLink } from '../src/files/extraPanes'
import { panes, toggleExpanded } from '../src/files/panes'
import { answerWorkFolders, confirmWorkFolders } from '../src/files/workFolders'
import { resetTree } from '../src/files/tree'
import { resetSession } from '../src/session'
import { resetSessions } from '../src/sessions'
import { registerServiceWorker, startSwBridge } from '../src/swBridge'
import { ui } from '../src/ui'
import { closeRightPanel, openRightPanel, resetRightPanel, rightPanel } from '../src/workspace/layout'
import { addRightView, rightView, type RightView, showRight } from '../src/workspace/rightView'
import { give, useAnyCore } from './any-core'
import { lastSocket, open, router, setScreenWidth, settle, useFakeCore, wrapper } from './harness'
import { byTest, dir, file, hello, LIST, listOf, page, signedIn } from './tree-helpers'

useFakeCore()
useAnyCore()

const KEY = 'alweice-hub-right-view'
const setWidth = (value: number) => {
  Object.defineProperty(window, 'innerWidth', { value, configurable: true })
  window.dispatchEvent(new Event('resize'))
}

let added: (() => void)[] = []
function fakeView(over: Partial<RightView> = {}): () => void {
  const view: RightView = {
    id: 'pulls',
    icon: 'commit',
    label: 'Fake',
    count: () => 0,
    countLabel: (n) => `${n} waiting`,
    shown: () => true,
    component: defineComponent(() => () => h('p', { 'data-test': 'fake-view' }, 'the fake')),
    ...over,
  }
  const remove = addRightView(view)
  added.push(remove)
  return remove
}

beforeEach(() => {
  setWidth(1600)
  resetRightPanel()
  resetTree()
})
afterEach(() => {
  for (const remove of added.splice(0)) remove()
  resetConflicts()
  answerWorkFolders(false)
  panes.extra = []
  closeRightPanel()
  setWidth(1024)
  vi.restoreAllMocks()
})

const MANY = Array.from({ length: 200 }, (_, i) => file(`f${i}`))
async function start(path = '/sessions/S1') {
  signedIn()
  give(LIST('/w/p'), page('/w/p', [dir('a'), ...MANY]))
  await open(path)
  openRightPanel()
  await settle()
  await hello()
}
async function reload() {
  wrapper.unmount()
  resetSession()
  resetSessions()
  resetRightPanel()
  signedIn()
  await open('/sessions/S1')
}

const icon = (id: string) => wrapper.find(`[data-test=right-view][data-view=${id}]`)
const icons = () => wrapper.findAll('[data-test=right-view]').map((b) => b.attributes('data-view'))
const pressed = () =>
  wrapper
    .findAll('[data-test=right-view]')
    .filter((b) => b.attributes('aria-pressed') === 'true')
    .map((b) => b.attributes('data-view'))
async function pick(id: string) {
  await icon(id).trigger('click')
  await settle()
}
const area = () => byTest('files-area').element as HTMLElement
const filesSeen = () => area().style.display !== 'none'
const columns = () => byTest('files-columns').element as HTMLElement
const tree = () => listOf('main').get('[data-test=tree]').element as HTMLElement
const cols = () =>
  (byTest('sidebar').element.parentElement as HTMLElement).style.getPropertyValue('--rail-cols')

describe('the views of the side panel', () => {
  it('switching keeps the files', async () => {
    fakeView({ id: 'git', label: 'Last' })
    fakeView()
    await start()
    expect(icons()).toEqual(['files', 'pulls', 'git'])
    expect(pressed()).toEqual(['files'])
    for (const [id, name] of [['files', 'Files'], ['pulls', 'Fake'], ['git', 'Last']]) {
      expect(icon(id!).element.tagName).toBe('BUTTON')
      expect(icon(id!).attributes('aria-label')).toBe(name)
      expect(icon(id!).attributes('data-tip')).toBe(name)
    }

    openFolderLink('local', '/w/x')
    toggleExpanded(panes.main, '/w/p/a')
    await settle()
    const before = { area: area(), tree: tree() }
    tree().scrollTop = 900
    tree().dispatchEvent(new Event('scroll'))
    columns().scrollLeft = 70
    await pick('pulls')
    expect(pressed()).toEqual(['pulls'])
    expect(byTest('fake-view').text()).toBe('the fake')
    expect(filesSeen()).toBe(false)
    expect(area()).toBe(before.area)

    tree().scrollTop = 0
    tree().dispatchEvent(new Event('scroll'))
    columns().scrollLeft = 0
    await pick('files')
    expect(byTest('fake-view').exists()).toBe(false)
    expect(filesSeen()).toBe(true)
    expect(tree()).toBe(before.tree)
    expect(tree().scrollTop).toBe(900)
    expect(columns().scrollLeft).toBe(70)
    expect(panes.main.location?.expanded).toEqual(['/w/p/a'])
  })

  it('remembers the view', async () => {
    fakeView({ id: 'git' })
    await start()
    await pick('git')
    await reload()
    expect(pressed()).toEqual(['git'])
    await byTest('files-button').trigger('click')
    expect(byTest('right-panel').exists()).toBe(false)
    await byTest('files-button').trigger('click')
    expect(pressed()).toEqual(['git'])

    localStorage.setItem(KEY, 'elsewhere')
    await reload()
    expect(pressed()).toEqual(['files'])
    expect(filesSeen()).toBe(true)
  })

  it('a view that comes and goes', async () => {
    const shown = ref<boolean | null>(true)
    const count = ref(3)
    const parts = { shown: () => shown.value, count: () => count.value }
    const remove = fakeView(parts)
    await start()
    const badge = (test: string) => byTest(test).find('[data-test=count-badge]')
    for (const test of ['files-button', 'narrow-files']) {
      expect(badge(test).text()).toBe('3')
      expect(byTest(test).attributes('aria-label')).toBe('Side panel, 3 waiting')
    }
    expect(icon('pulls').get('[data-test=count-badge]').text()).toBe('3')
    expect(icon('pulls').attributes('aria-label')).toBe('Fake, 3 waiting')
    count.value = 0
    await nextTick()
    expect(wrapper.find('[data-test=count-badge]').exists()).toBe(false)
    expect(icon('pulls').attributes('aria-label')).toBe('Fake')
    expect(byTest('files-button').attributes('aria-label')).toBe('Side panel')
    count.value = 3

    ;(icon('pulls').element as HTMLElement).focus()
    await pick('pulls')
    shown.value = false
    await settle()
    expect(icons()).toEqual(['files'])
    expect(filesSeen()).toBe(true)
    expect(document.activeElement).toBe(icon('files').element)
    expect(badge('files-button').exists()).toBe(false)

    shown.value = true
    await nextTick()
    await pick('pulls')
    remove()
    shown.value = null
    await reload()
    const waits = () => {
      expect(byTest('right-view-loading').text()).toBe('Loading…')
      expect(icons()).toEqual(['files'])
      expect(filesSeen()).toBe(false)
      expect(localStorage.getItem(KEY)).toBe('pulls')
    }
    waits()
    fakeView(parts)
    await settle()
    waits()
    shown.value = true
    await settle()
    expect(byTest('fake-view').exists()).toBe(true)
    expect(pressed()).toEqual(['pulls'])
    shown.value = false
    await settle()
    expect(pressed()).toEqual(['files'])
    expect(localStorage.getItem(KEY)).toBe('files')
  })

  it('a view that goes leaves the focus where the user types', async () => {
    const shown = ref(true)
    fakeView({ shown: () => shown.value })
    await start()
    await pick('pulls')
    const field = byTest('search').element as HTMLElement
    field.focus()
    shown.value = false
    await settle()
    expect(pressed()).toEqual(['files'])
    expect(document.activeElement).toBe(field)
  })

  it('one list wide', async () => {
    fakeView()
    await start()
    openFolderLink('local', '/w/x')
    openFolderLink('local', '/w/y')
    await settle()
    expect(cols()).toBe('280px minmax(0,1fr) 840px')
    const handles = () => wrapper.findAll('[data-test=right-resize]')
    expect(handles()).toHaveLength(1)

    await pick('pulls')
    expect(cols()).toBe('280px minmax(0,1fr) 280px')
    expect(handles()).toHaveLength(1)
    const handle = handles()[0]!
    await handle.trigger('keydown', { key: 'ArrowLeft' })
    expect(cols()).toBe('280px minmax(0,1fr) 296px')
    await handle.trigger('dblclick')
    expect(rightPanel.width).toBe(280)
    const el = handle.element as HTMLElement
    el.setPointerCapture = () => {}
    el.dispatchEvent(new MouseEvent('pointerdown', { button: 0, clientX: 1000 }))
    el.dispatchEvent(new MouseEvent('pointermove', { clientX: 960 }))
    el.dispatchEvent(new MouseEvent('pointerup'))
    await settle()
    expect(cols()).toBe('280px minmax(0,1fr) 320px')

    await pick('files')
    expect(cols()).toBe('280px minmax(0,1fr) 840px')
    expect(rightPanel.width).toBe(320)
    expect(handles()).toHaveLength(1)
    expect(handles()[0]!.attributes('aria-valuenow')).toBe('320')
  })

  it('one list wide, in a window too small for the main list as it is', async () => {
    fakeView()
    await start()
    rightPanel.width = 480
    openFolderLink('local', '/w/x')
    await settle()
    setWidth(1100)
    await settle()
    expect(rightPanel.width).toBe(480)
    await pick('pulls')
    expect(cols()).toBe('280px minmax(0,1fr) 340px')
    await pick('files')
    expect(rightPanel.width).toBe(480)
  })
})

describe('the files come forward', () => {
  const comesForward = async () => {
    await settle()
    expect(pressed()).toEqual(['files'])
    expect(filesSeen()).toBe(true)
  }
  beforeEach(async () => {
    fakeView({ id: 'git' })
    await start()
    await pick('git')
    expect(filesSeen()).toBe(false)
  })

  it("for a folder's link", async () => {
    openFolderLink('local', '/w/x')
    await comesForward()
    const list = listOf(panes.extra[0]!.id)
    expect(list.isVisible()).toBe(true)

    await pick('git')
    openFolderLink('local', '/w/x')
    await comesForward()
    expect(panes.extra).toHaveLength(1)
  })

  it('for `?transfers`', async () => {
    await router.push('/sessions/S1?transfers')
    await comesForward()
    expect(byTest('transfers').isVisible()).toBe(true)
  })

  it('for a clicked notice of a transfer', async () => {
    const heard: ((e: unknown) => void)[] = []
    const container = {
      register: () => Promise.resolve(null),
      addEventListener: (_: string, fn: (e: unknown) => void) => heard.push(fn),
      removeEventListener: () => {},
      startMessages: () => {},
    }
    vi.stubGlobal('navigator', Object.assign(Object.create(navigator), { serviceWorker: container }))
    registerServiceWorker()
    startSwBridge(router)
    const source = { scriptURL: `${location.origin}/sw.js` }
    heard[0]!({ source, data: { type: 'alweice-open-transfers' }, ports: [] })
    await comesForward()
    expect(byTest('transfers').isVisible()).toBe(true)
  })

  it('for a name that is there already, of a paste or an upload', async () => {
    void askConflicts([{ key: 'a', name: 'a.txt', existing: 'file', incoming: 'file' }])
    await comesForward()
    expect(byTest('conflict-dialog').isVisible()).toBe(true)
  })

  it('for a question about a running job', async () => {
    const job = {
      id: 'J1',
      op: 'copy',
      state: 'asking',
      dest: '/w/p',
      conflicts: [{ rel: 'a.txt', existing: 'file', incoming: 'file' }],
    }
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'files.job',
      session: null,
      data: { job },
    })
    await comesForward()
    expect(byTest('conflict-dialog').isVisible()).toBe(true)
  })

  it('for conversations that work in a folder to be moved', async () => {
    void confirmWorkFolders('local', ['/w/p'])
    await comesForward()
    expect(byTest('work-folders-ask').isVisible()).toBe(true)
  })

  it('only while the panel is open', async () => {
    closeRightPanel()
    void askConflicts([{ key: 'a', name: 'a.txt', existing: 'file', incoming: 'file' }])
    await settle()
    expect(rightPanel.open).toBe(false)
    expect(rightView.value).toBe('git')
    openRightPanel()
    await comesForward()
  })
})

describe('on a narrow screen', () => {
  it('the icons and Close are in one row, and a view is drawn only in the open drawer', async () => {
    setScreenWidth(375)
    fakeView()
    await start()
    setWidth(375)
    showRight('pulls')
    await settle()
    expect(ui.rightDrawer).toBe(true)
    expect(byTest('fake-view').exists()).toBe(true)
    expect(byTest('right-close').element.parentElement).toBe(icon('files').element.parentElement)
    await byTest('right-close').trigger('click')
    expect(byTest('fake-view').exists()).toBe(false)
  })
})
