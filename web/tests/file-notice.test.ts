// The result of a change to files (PRD-38), at the bottom of the files panel: its text, its
// buttons, when it goes, and where the bottom of the panel is.
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h } from 'vue'
import FileNotice from '../src/components/files/FileNotice.vue'
import FilesArea from '../src/components/files/FilesArea.vue'
import { addPanelFooter, panelFooter } from '../src/files/footer'
import { hideNotice, notify } from '../src/files/notice'
import { panes } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { session } from '../src/session'
import { useFakeCore } from './harness'

useFakeCore()

let w: VueWrapper

beforeEach(() => {
  vi.useFakeTimers()
  w = mount(FileNotice, { attachTo: document.body })
})

afterEach(() => {
  w.unmount()
  hideNotice()
  vi.useRealTimers()
})

const notice = () => w.find('[data-test=file-notice]')
const text = () => w.find('[data-test=file-notice-text]').text()
const buttons = () =>
  w.findAll('[data-test=file-notice] button').map((b) => b.text() || b.attributes('aria-label'))
const items = (...names: string[]) => names.map((name) => ({ name }))

describe('notify', () => {
  it('says what was deleted, offers Undo, and goes after 10 seconds', async () => {
    const undo = vi.fn()
    notify({ action: 'Deleted', items: items('a', 'b'), undo })
    await flushPromises()
    expect(text()).toBe('Deleted 2 items.')
    expect(notice().attributes('role')).toBe('status')
    expect(buttons()).toEqual(['Undo', 'Close'])
    vi.advanceTimersByTime(9999)
    await flushPromises()
    expect(notice().exists()).toBe(true)
    vi.advanceTimersByTime(1)
    await flushPromises()
    expect(notice().exists()).toBe(false)
  })

  it('undoes once and goes', async () => {
    const undo = vi.fn()
    notify({ action: 'Deleted', items: items('report.md'), undo })
    await flushPromises()
    expect(text()).toBe('Deleted report.md.')
    await w.find('[data-test=file-notice-undo]').trigger('click')
    expect(undo).toHaveBeenCalledTimes(1)
    expect(notice().exists()).toBe(false)
  })

  it('says a sentence of its own: done goes after 5 seconds, failed stays', async () => {
    notify({ text: 'Path copied.', failed: false })
    await flushPromises()
    expect(text()).toBe('Path copied.')
    expect(notice().attributes('role')).toBe('status')
    expect(buttons()).toEqual(['Close'])
    vi.advanceTimersByTime(5000)
    await flushPromises()
    expect(notice().exists()).toBe(false)

    notify({ text: "Couldn't copy the path.", failed: true })
    await flushPromises()
    expect(notice().attributes('role')).toBe('alert')
    vi.advanceTimersByTime(60_000)
    await flushPromises()
    expect(text()).toBe("Couldn't copy the path.")
  })

  it('says what was copied and goes after 5 seconds', async () => {
    notify({ action: 'Copied', items: items('a', 'b', 'c') })
    await flushPromises()
    expect(text()).toBe('Copied 3 items.')
    expect(buttons()).toEqual(['Close'])
    vi.advanceTimersByTime(4999)
    await flushPromises()
    expect(notice().exists()).toBe(true)
    vi.advanceTimersByTime(1)
    await flushPromises()
    expect(notice().exists()).toBe(false)
  })

  it('stays with Details when an item failed', async () => {
    notify({
      action: 'Deleted',
      items: [
        { name: 'a.txt' },
        { name: 'x.txt', error: { code: 'IN_USE', message: 'It is in use.' } },
        { name: 'b.txt' },
      ],
      undo: () => {},
    })
    await flushPromises()
    expect(text()).toBe('Deleted 2 of 3. 1 failed.')
    expect(notice().attributes('role')).toBe('alert')
    expect(buttons()).toEqual(['Undo', 'Details', 'Close'])
    vi.advanceTimersByTime(60_000)
    await flushPromises()
    expect(notice().exists()).toBe(true)
    expect(w.find('[data-test=file-notice-list]').exists()).toBe(false)
    await w.find('[data-test=file-notice-details]').trigger('click')
    expect(w.findAll('[data-test=file-notice-list] li').map((li) => li.text())).toEqual([
      'x.txt — in use by another program',
    ])
    await w.find('[data-test=file-notice-close]').trigger('click')
    expect(notice().exists()).toBe(false)
  })

  it('stays with Details when an item took another name', async () => {
    notify({
      action: 'Uploaded',
      items: [{ name: 'a:b.png', savedAs: 'a_b.png' }, { name: 'c.png' }],
    })
    await flushPromises()
    expect(text()).toBe('Uploaded 2 of 2.')
    expect(notice().attributes('role')).toBe('status')
    vi.advanceTimersByTime(60_000)
    await flushPromises()
    await w.find('[data-test=file-notice-details]').trigger('click')
    expect(w.findAll('[data-test=file-notice-list] li').map((li) => li.text())).toEqual([
      'a:b.png — saved as a_b.png',
    ])
  })

  it('gives each reason in words, and the core message for any other', async () => {
    const failed = (code: string) => ({ name: code, error: { code, message: `core says ${code}` } })
    notify({
      action: 'Moved',
      items: [
        'PERMISSION_DENIED',
        'DISK_FULL',
        'ITEM_GONE',
        'SKIPPED_NEW_CONFLICT',
        'NAME_TAKEN',
      ].map(failed),
    })
    await flushPromises()
    expect(text()).toBe('Moved 0 of 5. 5 failed.')
    await w.find('[data-test=file-notice-details]').trigger('click')
    expect(w.findAll('[data-test=file-notice-list] li').map((li) => li.text())).toEqual([
      'PERMISSION_DENIED — permission denied',
      'DISK_FULL — disk is full',
      'ITEM_GONE — no longer here',
      'SKIPPED_NEW_CONFLICT — skipped: a new item with this name appeared',
      'NAME_TAKEN — core says NAME_TAKEN',
    ])
  })

  it('replaces the notice shown, and its timer', async () => {
    notify({ action: 'Copied', items: items('a') })
    vi.advanceTimersByTime(4000)
    notify({ action: 'Deleted', items: items('b'), undo: () => {} })
    await flushPromises()
    expect(text()).toBe('Deleted b.')
    vi.advanceTimersByTime(9000)
    await flushPromises()
    expect(text()).toBe('Deleted b.')
  })

  it('does not take the focus', async () => {
    const outside = document.createElement('button')
    document.body.append(outside)
    outside.focus()
    notify({ action: 'Deleted', items: items('a'), undo: () => {} })
    await flushPromises()
    expect(document.activeElement).toBe(outside)
    outside.remove()
  })
})

describe('the bottom of the files panel', () => {
  let panel: VueWrapper | null = null

  afterEach(() => {
    panel?.unmount()
    panel = null
    panes.main.location = null
    panelFooter.splice(0)
    resetTree()
  })

  it('has the parts of a list in it, then those of the panel, the notice last', async () => {
    session.phase = 'ready'
    session.signedIn = true
    const part = (name: string) => defineComponent({ render: () => h('p', { 'data-part': name }) })
    addPanelFooter('upload', 30, part('upload'), 'area')
    addPanelFooter('selection', 10, part('selection'), 'pane')
    addPanelFooter('ask', 90, part('ask'), 'area')
    addPanelFooter('paste', 20, part('paste'), 'area')
    addPanelFooter('selection', 10, part('selection'), 'pane')
    panes.main.location = { machine: 'local', root: '/w', expanded: [] }
    notify({ action: 'Copied', items: items('a') })
    panel = mount(FilesArea, { attachTo: document.body })
    await flushPromises()
    const get = (test: string) => panel!.get(`[data-test=${test}]`).element
    const inside = (el: Element) =>
      [...el.children].map((c) => c.getAttribute('data-part') ?? c.getAttribute('data-test'))
    // Beside the tree, not in it: the list ends with its own parts, right after its tree.
    const list = get('file-panel')
    expect(inside(list).slice(-2)).toEqual(['tree', 'pane-footer'])
    expect(inside(get('pane-footer'))).toEqual(['selection'])
    // The panel's come right after the lists.
    expect(inside(get('files-area')).slice(0, 2)).toEqual(['files-columns', 'panel-footer'])
    expect(inside(get('panel-footer'))).toEqual(['paste', 'upload', 'ask', 'file-notice'])
  })
})
