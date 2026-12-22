// The frame around a file being edited (PRD-40): its save state, its controls, why a file cannot
// be edited, what is shown in place of the editor, and the slots other views use.
import { mount, type VueWrapper } from '@vue/test-utils'
import { EditorView } from '@codemirror/view'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, inject, nextTick, onBeforeUnmount, type Slot } from 'vue'
import type { MachineView } from '../src/api'
import EditFrame from '../src/components/files/EditFrame.vue'
import { focusEditorKey, onBarsShiftKey } from '../src/files/edit/editor'
import { type EditDoc, openEdit } from '../src/files/edit/edits'
import { fileTabEntry, resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs, TEXT_WRAP_KEY } from '../src/files/textPrefs'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { arrive, fakeFile } from './edit-helpers'
import { box, filesChanged, numbered, openEvents } from './file-tab-helpers'
import { setTouchPrimary, useFakeCore } from './harness'

useFakeCore()

const PATH = '/w/a.txt'
let mounted: VueWrapper[] = []

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  resetFileTabs()
  resetTextPrefs()
})
afterEach(() => {
  for (const w of mounted) w.unmount()
  mounted = []
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
})

type Slots = Record<string, Slot>
async function open({ path = PATH, m = 'local', slots = {} as Slots } = {}) {
  const w = mount(EditFrame, { props: { machine: m, path }, slots, attachTo: document.body })
  mounted.push(w)
  await arrive()
  return { w, doc: openEdit(m, path) }
}
type Frame = Awaited<ReturnType<typeof open>>['w']

const has = (w: Frame, name: string) => w.find(`[data-test=${name}]`).exists()
const textOf = (w: Frame, name: string) => w.get(`[data-test=${name}]`).text()
const contentOf = (w: Frame) =>
  w.get('[data-test=text-editor]').element.shadowRoot!.querySelector<HTMLElement>('.cm-content')!
const viewOf = (w: Frame) => EditorView.findFromDOM(contentOf(w))!
async function type(w: Frame, insert: string) {
  viewOf(w).dispatch({ changes: { from: 0, insert }, userEvent: 'input.type' })
  await nextTick()
}
async function pause() {
  await vi.advanceTimersByTimeAsync(1000)
  await arrive()
}
async function pick(w: Frame, label: string) {
  const options = w.findAll('[data-test=encoding-option]')
  await options.find((o) => o.text() === label)!.trigger('click')
  await arrive()
}

describe('Ctrl+S', () => {
  const press = (on: Element, init: KeyboardEventInit) => {
    const e = new KeyboardEvent('keydown', { bubbles: true, composed: true, cancelable: true, ...init })
    on.dispatchEvent(e)
    return e.defaultPrevented
  }

  it.each([{ ctrlKey: true }, { metaKey: true }])('saves at once wherever the focus is: %o (V5)', async (mod) => {
    const file = fakeFile(PATH, 'one')
    const page = document.body.appendChild(document.createElement('main'))
    page.id = 'workspace-content'
    const { w } = await open()
    await type(w, 'a')
    expect(press(contentOf(w), { key: 's', ...mod })).toBe(true)
    expect(file.saves).toHaveLength(1)
    await arrive()
    await type(w, 'b')
    expect(press(page, { key: 's', ...mod })).toBe(true)
    expect(file.saves).toHaveLength(2)
    await arrive()
    expect(press(page, { key: 's' })).toBe(false)
    expect(press(page, { key: 'd', ...mod })).toBe(false)

    mounted = []
    w.unmount()
    expect(press(page, { key: 's', ...mod })).toBe(false)
  })
})

describe('the row of controls', () => {
  it('tells whether what was typed is saved (V10)', async () => {
    const file = fakeFile(PATH, 'one')
    const { w } = await open()
    const row = w.get('[data-test=edit-toolbar]')
    const classes = row.classes()
    expect(classes).toContain('h-8')
    expect(textOf(w, 'edit-status')).toBe('')
    await type(w, 'a')
    expect(textOf(w, 'edit-status')).toBe('Saving…')
    await pause()
    expect(textOf(w, 'edit-status')).toBe('Saved')
    file.failSaves('DISK_FULL', 507)
    await type(w, 'b')
    await pause()
    expect(textOf(w, 'edit-status')).toBe('Not saved')
    expect(row.classes()).toEqual(classes)
  })

  it('reads the file again in another encoding, not while words are stuck (V11)', async () => {
    const file = fakeFile(PATH, '中文', { encoding: 'big5' })
    const { w, doc } = await open()
    const button = w.get('[data-test=encoding]')
    expect(button.text()).toBe('Big5')
    expect(button.attributes('data-tip')).toBe('Reopen with encoding')
    await button.trigger('click')
    await pick(w, 'GBK')
    expect(file.reads.at(-1)).toMatchObject({ encoding: 'gbk' })
    expect(button.text()).toBe('GBK')
    expect(viewOf(w).state.doc.toString()).toBe('\ufffd\ufffd')

    file.failSaves('DISK_FULL', 507)
    await type(w, 'a')
    await button.trigger('click')
    expect(button.attributes('aria-expanded')).toBe('true')
    await pause()
    expect(doc.stuck).toBe(true)
    const why = 'Save or discard your changes first.'
    expect(button.attributes()).toMatchObject({
      'aria-disabled': 'true',
      'data-tip': why,
      'aria-description': why,
      'aria-expanded': 'false',
    })
    await button.trigger('click')
    expect(button.attributes('aria-expanded')).toBe('false')
  })

  it('wraps lines when asked, for every text tab, and remembers it (V12)', async () => {
    fakeFile(PATH, 'one')
    fakeFile('/w/b.txt', 'two')
    const { w } = await open()
    const { w: other } = await open({ path: '/w/b.txt' })
    const toggle = w.get('[data-test=wrap-lines]')
    expect(toggle.text()).toBe('Wrap lines')
    expect(toggle.attributes('aria-pressed')).toBe('false')
    await toggle.trigger('click')
    expect(toggle.attributes('aria-pressed')).toBe('true')
    expect(contentOf(w).classList).toContain('cm-lineWrapping')
    expect(contentOf(other).classList).toContain('cm-lineWrapping')
    expect(localStorage.getItem(TEXT_WRAP_KEY)).toBe('true')
  })
})

describe('a file that cannot be edited', () => {
  const locked = (w: Frame) => {
    expect(contentOf(w).getAttribute('contenteditable')).toBe('false')
    expect(viewOf(w).state.readOnly).toBe(true)
  }

  it.each([
    ['of the Hub', { lock: 'hub' as const }, 'Hub needs this folder.'],
    ['in the trash', { lock: 'trash' as const }, 'Use Recently deleted to manage the trash.'],
    [
      'it may not write',
      { writable: false },
      "You can't edit this file. The Hub has no permission to change it.",
    ],
  ])('one %s: says so, and shows it in colors (V13)', async (_, over, why) => {
    fakeFile('/w/a.json', '{"a": 1}', over)
    const { w } = await open({ path: '/w/a.json' })
    expect(textOf(w, 'edit-note')).toBe(why)
    expect(w.get('[data-test=edit-note]').attributes('role')).toBe('status')
    expect(has(w, 'edit-note-encoding')).toBe(false)
    locked(w)
    vi.useRealTimers()
    await vi.waitFor(() =>
      expect(contentOf(w).querySelector('.cm-line span[class]')).not.toBeNull(),
    )
  })

  it('one with bytes that are no text in its encoding: until the right one is picked (V13)', async () => {
    const file = fakeFile(PATH, 'one', { readable: false })
    const { w } = await open()
    expect(textOf(w, 'edit-note')).toContain(
      "Some text can't be read as UTF-8. Choose the right encoding to edit this file.",
    )
    locked(w)
    const button = w.get('[data-test=edit-note-encoding]')
    expect(button.text()).toBe('Reopen with encoding')
    await button.trigger('click')
    expect(w.get('[data-test=encoding]').attributes('aria-expanded')).toBe('true')
    file.readable = true
    await pick(w, 'Big5')
    expect(has(w, 'edit-note')).toBe(false)
    expect(contentOf(w).getAttribute('contenteditable')).toBe('true')
    await type(w, 'a')
    await pause()
    expect(file.text).toBe('aone')
  })

  it('one too big: the text viewer, and the editor once it is smaller, at the same line (V14)', async () => {
    const file = fakeFile(PATH, numbered(300))
    file.failReads('TOO_BIG')
    openEvents()
    const { w } = await open()
    expect(textOf(w, 'edit-note')).toBe('This file is too big to edit here.')
    expect(w.get('[data-test=edit-note]').find('button').exists()).toBe(false)
    expect(has(w, 'text-viewer')).toBe(true)
    expect(has(w, 'text-editor')).toBe(false)
    expect(has(w, 'edit-toolbar')).toBe(false)
    const scroller = () => w.get('[data-test=text-scroll]').element
    scroller().scrollTop = 100 * 20 + 7
    scroller().dispatchEvent(new Event('scroll'))

    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    file.failReads(null)
    file.touch()
    filesChanged(PATH)
    await pause()
    expect(has(w, 'text-viewer')).toBe(false)
    expect(has(w, 'edit-note')).toBe(false)
    expect(scroll).toHaveBeenLastCalledWith(
      viewOf(w).state.doc.line(101).from,
      expect.objectContaining({ y: 'start', yMargin: -7 }),
    )
  })

  it('one that grew too big: the text viewer at the line the editor was at (V14)', async () => {
    const file = fakeFile(PATH, numbered(300))
    fileTabEntry('local', PATH).scroll = { line: 100, offset: 7 }
    file.failReads('TOO_BIG')
    const { w } = await open()
    expect(w.get('[data-test=text-scroll]').element.scrollTop).toBe(100 * 20 + 7)
  })

  it('one on an older Hub: the text viewer until it is updated (V14)', async () => {
    const machine = (over: Partial<MachineView>) => {
      machinesState.list = [box(over)]
      machinesState.order = ['local', 'm1']
      machinesState.loaded = true
    }
    machine({ remoteVersion: '0.8.0' })
    fakeFile(PATH, 'one', {}, 'm1')
    const { w } = await open({ m: 'm1' })
    const note = (version: string) =>
      `box runs Hub ${version}. Update it in Machines to edit its files.`
    expect(textOf(w, 'edit-note')).toBe(note('0.8.0'))
    expect(has(w, 'text-viewer')).toBe(true)
    expect(has(w, 'edit-toolbar')).toBe(false)
    machine({ remoteVersion: undefined })
    await arrive()
    expect(textOf(w, 'edit-note')).toBe(note('Unknown version'))
    machine({ features: ['files', 'files-edit'] })
    await arrive()
    expect(has(w, 'edit-note')).toBe(false)
    expect(viewOf(w).state.doc.toString()).toBe('one')
  })
})

describe('without a text to show', () => {
  const middle: Slots = { default: () => [h('p', { 'data-test': 'other' })] }

  it('is loading, whatever is in the slot (V15)', async () => {
    const file = fakeFile(PATH, 'one')
    const release = file.holdReads()
    const { w } = await open({ slots: middle })
    expect(textOf(w, 'edit-loading')).toBe('Loading…')
    expect(has(w, 'other')).toBe(false)
    expect(has(w, 'edit-toolbar')).toBe(false)
    release()
    await arrive()
    expect(has(w, 'edit-loading')).toBe(false)
    expect(has(w, 'other')).toBe(true)
  })

  it.each([
    ['cannot be read', 'one', 'IO'],
    ['is no text', '\0one', null],
  ])('says that one %s, and reads it again when asked (V15)', async (_, text, code) => {
    const file = fakeFile(PATH, text)
    file.failReads(code)
    const { w } = await open({ slots: { ...middle, mode: () => [h('i', { 'data-test': 'modes' })] } })
    expect(textOf(w, 'edit-error')).toBe('Cannot read this file.')
    expect(has(w, 'other')).toBe(false)
    const row = w.get('[data-test=edit-toolbar]').element
    expect([...row.children].map((c) => c.getAttribute('data-test'))).toEqual(['modes'])
    file.failReads(null)
    file.text = 'two'
    expect(textOf(w, 'edit-retry')).toBe('Retry')
    await w.get('[data-test=edit-retry]').trigger('click')
    await arrive()
    expect(has(w, 'edit-error')).toBe(false)
    expect(has(w, 'other')).toBe(true)
  })
})

describe('the slots', () => {
  let focusEditor: () => void
  const Uses = defineComponent({
    setup() {
      focusEditor = inject(focusEditorKey)!
      return () => h('i', { 'data-test': 'bar' })
    },
  })
  const bars: Slot = () => [h(Uses)]

  it('are where they belong, each given the file (V16)', async () => {
    fakeFile(PATH, 'one')
    const given: EditDoc[] = []
    const slot =
      (name: string): Slot =>
      ({ doc }: { doc: EditDoc }) => {
        given.push(doc)
        return [h('i', { 'data-test': name })]
      }
    const { w, doc } = await open({ slots: { bars: slot('bar'), mode: slot('modes') } })
    const order = w.findAll('[data-test]').map((x) => x.attributes('data-test'))
    expect(order.slice(0, 4)).toEqual(['edit-frame', 'bar', 'edit-toolbar', 'modes'])
    expect(order.at(-1)).toBe('text-editor')
    expect(given.every((x) => x === doc)).toBe(true)
  })

  it('another middle keeps what is about the file, not what is about the editor (V16)', async () => {
    fakeFile(PATH, 'one', { writable: false })
    const { w } = await open({
      slots: { bars, mode: () => [h('i')], default: () => [h('p', { 'data-test': 'other' })] },
    })
    expect(has(w, 'other')).toBe(true)
    expect(has(w, 'text-editor')).toBe(false)
    for (const kept of ['bar', 'edit-status', 'encoding']) expect(has(w, kept), kept).toBe(true)
    for (const gone of ['edit-undo', 'wrap-lines', 'edit-note']) expect(has(w, gone), gone).toBe(false)
    focusEditor()
    await arrive()
    expect(document.activeElement).toBe(document.body)
  })

  it('give the focus back to the editor, also one just shown again (V16)', async () => {
    fakeFile(PATH, 'one')
    const Host = defineComponent({
      props: { other: Boolean },
      setup: (p) => () =>
        h(EditFrame, { machine: 'local', path: PATH }, p.other ? { bars, default: () => [h('p')] } : { bars }),
    })
    const w = mount(Host, { attachTo: document.body })
    mounted.push(w)
    await arrive()
    const frame = w.getComponent(EditFrame) as unknown as Frame
    expect(document.activeElement).toBe(document.body)
    viewOf(frame).dispatch({ selection: { anchor: 2 } })
    await w.setProps({ other: true })
    expect(has(frame, 'text-editor')).toBe(false)
    void w.setProps({ other: false })
    focusEditor()
    await arrive()
    const host = frame.get('[data-test=text-editor]').element
    expect(document.activeElement).toBe(host)
    expect(host.shadowRoot!.activeElement).toBe(contentOf(frame))
    expect(viewOf(frame).state.selection.main.head).toBe(2)
  })
})

describe('what is above the editor', () => {
  const isAbove = (el: Element) =>
    el.parentElement?.getAttribute('data-test') === 'edit-frame' &&
    el === el.parentElement.firstElementChild
  let resized: (() => void)[] = []
  let height = 32
  beforeEach(() => {
    resized = []
    height = 32
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(readonly fn: () => void) {}
        observe(el: Element) {
          if (isAbove(el)) resized.push(this.fn)
        }
        unobserve() {}
        disconnect() {}
      },
    )
    const real = Element.prototype.getBoundingClientRect
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
      return isAbove(this) ? new DOMRect(0, 0, 100, height) : real.call(this)
    })
  })
  afterEach(() => void vi.unstubAllGlobals())
  function setHeight(px: number) {
    height = px
    for (const fn of resized) fn()
  }

  it('getting higher or lower does not move the line being read (V17)', async () => {
    fakeFile(PATH, numbered(300))
    const { w } = await open()
    const { scrollDOM } = viewOf(w)
    viewOf(w).focus()
    scrollDOM.scrollTop = 500
    setHeight(72)
    expect(scrollDOM.scrollTop).toBe(540)
    setHeight(72)
    expect(scrollDOM.scrollTop).toBe(540)
    setHeight(32)
    expect(scrollDOM.scrollTop).toBe(500)
    setHeight(72)
    scrollDOM.scrollTop = 10
    scrollDOM.dispatchEvent(new Event('scroll'))
    setHeight(32)
    expect(scrollDOM.scrollTop).toBe(0)
    expect(w.get('[data-test=text-editor]').element.shadowRoot!.activeElement).toBe(contentOf(w))
  })

  it('getting lower at the end of the text does not either (V17)', async () => {
    fakeFile(PATH, numbered(300))
    const { w } = await open()
    const { scrollDOM } = viewOf(w)
    let room = 560
    vi.spyOn(scrollDOM, 'scrollHeight', 'get').mockReturnValue(1000)
    vi.spyOn(scrollDOM, 'clientHeight', 'get').mockImplementation(() => room)
    scrollDOM.scrollTop = 430
    scrollDOM.dispatchEvent(new Event('scroll'))
    // What the browser does before it tells of the new height.
    room = 600
    scrollDOM.scrollTop = 400
    setHeight(-8)
    expect(scrollDOM.scrollTop).toBe(390)
  })

  it('tells what is in the middle instead, from when it is there (V17)', async () => {
    fakeFile(PATH, 'one')
    const told: number[] = []
    const Middle = defineComponent({
      setup() {
        onBeforeUnmount(inject(onBarsShiftKey)!((delta) => told.push(delta)))
        return () => h('p')
      },
    })
    const Host = defineComponent({
      props: { other: Boolean },
      setup: (p) => () =>
        h(EditFrame, { machine: 'local', path: PATH }, p.other ? { default: () => [h(Middle)] } : {}),
    })
    const w = mount(Host, { attachTo: document.body })
    mounted.push(w)
    await arrive()
    height = 50
    await w.setProps({ other: true })
    setHeight(50)
    expect(told).toEqual([])
    setHeight(90)
    expect(told).toEqual([40])
    await w.setProps({ other: false })
    setHeight(50)
    expect(told).toEqual([40])
  })
})

describe('the Undo button', () => {
  it('is on a phone: takes back what was typed, the focus where it was (V18)', async () => {
    setTouchPrimary(true)
    fakeFile(PATH, 'one')
    const { w, doc } = await open()
    const button = () => w.get<HTMLButtonElement>('[data-test=edit-undo]')
    expect(button().text()).toBe('Undo')
    expect(button().element.disabled).toBe(true)
    viewOf(w).focus()
    await type(w, 'a')
    expect(button().element.disabled).toBe(false)
    for (const name of ['pointerdown', 'mousedown']) {
      const e = new Event(name, { bubbles: true, cancelable: true })
      button().element.dispatchEvent(e)
      expect(e.defaultPrevented, name).toBe(true)
    }
    await button().trigger('click')
    expect(doc.text()).toBe('one')
    expect(button().element.disabled).toBe(true)
    expect(w.get('[data-test=text-editor]').element.shadowRoot!.activeElement).toBe(contentOf(w))
  })

  it('is not on a computer (V18)', async () => {
    fakeFile(PATH, 'one')
    const { w } = await open()
    expect(has(w, 'edit-undo')).toBe(false)
  })
})
