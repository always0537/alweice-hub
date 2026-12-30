// Selecting several items of the tree (PRD-38 C6a): Ctrl and Shift with a mouse, touch's
// selection mode, the bar at the panel's bottom, and downloading the selection (V5–V7).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { downloadUrl } from '../src/files/api'
import { panes, setMachine } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { clearSelection, selection, setSelection, type EntryRow } from '../src/files/treeActions'
import { activeTab } from '../src/workspace/tabs'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, calls, setTouchPrimary, settle, useFakeCore, wrapper } from './harness'
import {
  byTest,
  dir,
  file,
  iconName,
  itemOf,
  LIST,
  openMenu,
  openPanel,
  page,
  pick,
  rowOf,
  remote,
  sent,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
})
afterEach(() => {
  closeRightPanel()
  vi.restoreAllMocks()
})

const P = page(
  '/w/p',
  [dir('docs'), file('a'), file('b'), file('c'), file('d'), file('e')],
  { parent: '/w' },
)

async function tree() {
  remote()
  answer(LIST('/w/p'), P)
  answer(LIST('/w/p/docs'), page('/w/p/docs', [file('x')], { parent: '/w/p' }))
  await openPanel()
}
const noFileTab = () => expect(activeTab.value?.kind).toBe('session')

const click = async (path: string, keys: { ctrlKey?: boolean; shiftKey?: boolean; metaKey?: boolean } = {}) => {
  await itemOf(path).trigger('click', keys)
  await settle()
}
const chosen = () =>
  wrapper
    .findAll('[data-test=tree-row][data-selected]')
    .map((r) => r.attributes('data-path'))
const picked = () => selection('local', 'main').value
const bar = () => byTest('selection-bar')
const barButtons = () =>
  bar()
    .findAll('[data-action]')
    .map(iconName)
/** What is on the bar in order, `|` for a line between groups. */
const barLine = () =>
  byTest('selection-actions')
    .findAll('[data-action], [data-test=selection-line], [data-test=selection-clear]')
    .map((b) => (b.attributes('data-test') === 'selection-line' ? '|' : iconName(b)))

describe('with a mouse (V5)', () => {
  it('Ctrl and Shift change the selection only; a plain click clears it and opens', async () => {
    await tree()
    await click('/w/p/a', { ctrlKey: true })
    await click('/w/p/c', { ctrlKey: true })
    expect(picked()).toEqual(['/w/p/a', '/w/p/c'])
    expect(chosen()).toEqual(['/w/p/a', '/w/p/c'])
    expect(rowOf('/w/p/a').attributes('aria-selected')).toBe('true')
    expect(rowOf('/w/p/b').attributes('aria-selected')).toBe('false')
    noFileTab()
    expect(calls.some((c) => c.path === '/api/files/link')).toBe(false)

    // From the anchor, the row pressed last with Ctrl, as Windows' Explorer does.
    await click('/w/p/e', { shiftKey: true })
    expect(chosen()).toEqual(['/w/p/c', '/w/p/d', '/w/p/e'])
    await click('/w/p/d', { ctrlKey: true })
    expect(chosen()).toEqual(['/w/p/c', '/w/p/e'])
    // Meta is the Mac's Ctrl.
    await click('/w/p/a', { metaKey: true })
    expect(chosen()).toEqual(['/w/p/a', '/w/p/c', '/w/p/e'])

    // A folder with Ctrl is selected, not opened.
    await click('/w/p/docs', { ctrlKey: true })
    expect(rowOf('/w/p/docs').attributes('aria-expanded')).toBe('false')
    expect(picked()).toContain('/w/p/docs')

    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    answer('GET /api/files/content?path=%2Fw%2Fp%2Fb&offset=0', 'pending')
    await click('/w/p/b')
    expect(picked()).toEqual([])
    expect(activeTab.value).toEqual({ kind: 'file', machine: 'local', path: '/w/p/b' })
  })

  it('the bar says how many, offers what fits them all, and ✕ clears it', async () => {
    await tree()
    expect(bar().exists()).toBe(false)
    await click('/w/p/a', { ctrlKey: true })
    await click('/w/p/b', { ctrlKey: true })
    expect(byTest('selection-count').text()).toBe('2 selected')
    expect(barButtons()).toEqual(['Copy', 'Cut', 'Copy path', 'Download', 'Delete', 'Delete permanently'])
    expect(byTest('selection-number').text()).toBe('2')
    for (const b of bar().findAll('[data-action]')) {
      expect(b.attributes('data-tip')).toBe(b.attributes('aria-label'))
    }
    const icons = bar().findAll('svg').map((s) => s.element.innerHTML)
    expect(new Set(icons).size).toBe(7)
    const clear = byTest('selection-clear')
    expect(clear.attributes('aria-label')).toBe('Clear selection')
    // Outside the tree, which only gets shorter.
    expect(wrapper.get('[data-test=tree]').element.contains(bar().element)).toBe(false)
    await clear.trigger('click')
    await settle()
    expect(bar().exists()).toBe(false)
    expect(chosen()).toEqual([])
  })

  it('items of different folders go together; another machine clears them', async () => {
    await tree()
    await click('/w/p/docs')
    await click('/w/p/docs/x', { ctrlKey: true })
    await click('/w/p/a', { ctrlKey: true })
    expect(picked()).toEqual(['/w/p/docs/x', '/w/p/a'])
    answer(LIST('~', 0, 'm1'), 'pending')
    setMachine(panes.main, 'm1')
    await settle()
    expect(picked()).toEqual([])
    expect(bar().exists()).toBe(false)
  })
})

describe('on touch (V6)', () => {
  it('Select starts the selection mode: ticks where the arrow was, a tap ticks, ✕ ends it', async () => {
    setTouchPrimary(true)
    await tree()
    await openMenu('/w/p/a')
    await pick('Select')
    expect(chosen()).toEqual(['/w/p/a'])
    const checks = () => wrapper.findAll('[data-test=tree-check]')
    expect(checks()).toHaveLength(6)
    expect(rowOf('/w/p/a').get('[data-test=tree-check]').attributes('data-checked')).toBe('true')
    // In place of the folder's arrow.
    expect(rowOf('/w/p/docs').find('[data-test=tree-item] svg').exists()).toBe(true)
    expect(rowOf('/w/p/docs').get('[data-test=tree-item]').element.firstElementChild).toBe(
      rowOf('/w/p/docs').get('[data-test=tree-check]').element,
    )

    await click('/w/p/b')
    await click('/w/p/docs')
    expect(chosen()).toEqual(['/w/p/docs', '/w/p/a', '/w/p/b'])
    noFileTab()
    expect(rowOf('/w/p/docs').attributes('aria-expanded')).toBe('false')
    await click('/w/p/a')
    expect(picked()).toEqual(['/w/p/b', '/w/p/docs'])

    await byTest('selection-clear').trigger('click')
    await settle()
    expect(checks()).toHaveLength(0)
    expect(bar().exists()).toBe(false)
  })

  it('Select is a touch item only', async () => {
    await tree()
    await openMenu('/w/p/a')
    expect(wrapper.findAll('[data-test=row-menu] [role=menuitem]').map((i) => i.text())).not.toContain(
      'Select',
    )
  })
})

describe('the groups on the bar', () => {
  const all = ['Copy', 'Cut', 'Copy path', 'Download']
  const deletes = ['|', 'Delete', 'Delete permanently', '|', 'Clear selection']

  it('the two that delete stand between two lines', async () => {
    await tree()
    await click('/w/p/a', { ctrlKey: true })
    expect(barLine()).toEqual([...all, ...deletes])
    // A folder too: the zip of one folder says so, several items do not.
    await click('/w/p/docs', { ctrlKey: true })
    expect(barLine()).toEqual([...all, ...deletes])
    await click('/w/p/a', { ctrlKey: true })
    expect(barLine()).toEqual(['Copy', 'Cut', 'Copy path', 'Download as zip', ...deletes])
  })

  it('no lines without them, a protected item among those selected', async () => {
    remote()
    answer(LIST('/w/p'), page('/w/p', [file('a'), file('hub', { lock: 'hub' })], { parent: '/w' }))
    await openPanel()
    await click('/w/p/a', { ctrlKey: true })
    await click('/w/p/hub', { ctrlKey: true })
    expect(barLine()).toEqual(['Copy', 'Copy path', 'Download', 'Clear selection'])
  })
})

describe('downloading the selection (V7)', () => {
  it('several go as one zip by a code; one file from its own address', async () => {
    const clicked: string[] = []
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      clicked.push(this.getAttribute('href')!)
    })
    await tree()
    answer('POST /api/files/download/batch', { status: 200, body: { code: 'K1' } })
    await click('/w/p/a', { ctrlKey: true })
    await click('/w/p/b', { ctrlKey: true })
    await bar().get('[data-action=download]').trigger('click')
    await settle()
    expect(sent('POST /api/files/download/batch')).toEqual([{ paths: ['/w/p/a', '/w/p/b'] }])
    expect(clicked).toEqual(['/api/files/download?batch=K1'])

    await click('/w/p/b', { ctrlKey: true })
    const one = bar().get('[data-action=download]')
    expect(one.element.tagName).toBe('A')
    expect(iconName(one)).toBe('Download')
    expect(one.attributes('href')).toBe(downloadUrl('local', '/w/p/a'))
    expect(one.attributes()).toHaveProperty('download')
    expect(sent('POST /api/files/download/batch')).toHaveLength(1)
  })

  it('too many says so beside the bar, not as a notice', async () => {
    await tree()
    const many = Array.from(
      { length: 1001 },
      (_, i): EntryRow => ({
        kind: 'entry',
        key: `local\u0000/w/p/f${i}`,
        path: `/w/p/f${i}`,
        name: `f${i}`,
        dir: false,
        hidden: false,
        depth: 0,
        expanded: false,
        lock: null,
        inside: undefined,
      }),
    )
    setSelection('local', many, 'main')
    await settle()
    await bar().get('[data-action=download]').trigger('click')
    await settle()
    const alert = byTest('selection-error')
    expect(alert.attributes('role')).toBe('alert')
    expect(alert.text()).toBe('Select at most 1000 items to download.')
    expect(byTest('file-notice').exists()).toBe(false)
    expect(sent('POST /api/files/download/batch')).toHaveLength(0)
  })
})

describe('downloading several from an older remote Hub (V4, V7)', () => {
  it('is not offered: it takes a code that Hub cannot give; one item still downloads', async () => {
    remote({ features: ['files'], remoteVersion: '0.8.2' })
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [file('a'), file('b')], { parent: '/r' }))
    await openPanel('/m/m1/sessions/S9')
    await click('/r/x/a', { ctrlKey: true })
    expect(barButtons()).toEqual(['Copy path', 'Download'])
    await click('/r/x/b', { ctrlKey: true })
    expect(barButtons()).toEqual(['Copy path'])
    await openMenu('/r/x/a')
    const items = wrapper.findAll('[data-test=row-menu] [role=menuitem]')
    expect(items.map((i) => i.text())).toEqual(['Copy path'])
  })

  it('a failure from a selected row’s menu shows on the bar too', async () => {
    await tree()
    const many = Array.from(
      { length: 1001 },
      (_, i): EntryRow => ({
        kind: 'entry',
        key: i === 0 ? 'local\u0000/w/p/a' : `local\u0000/w/p/f${i}`,
        path: i === 0 ? '/w/p/a' : `/w/p/f${i}`,
        name: `f${i}`,
        dir: false,
        hidden: false,
        depth: 0,
        expanded: false,
        lock: null,
        inside: undefined,
      }),
    )
    setSelection('local', many, 'main')
    await settle()
    await openMenu('/w/p/a')
    await pick('Download')
    expect(byTest('selection-error').text()).toBe('Select at most 1000 items to download.')
  })
})
