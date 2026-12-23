// The text editor (PRD-40): CodeMirror in a shadow root, and what it hands to and takes from the
// file's `EditDoc`. jsdom has no layout: where it scrolls to is seen in what is asked of
// CodeMirror, not on the screen.
import { LanguageDescription } from '@codemirror/language'
import { languages } from '@codemirror/language-data'
import { EditorSelection, EditorState, Text } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, type MockInstance, onTestFinished, vi } from 'vitest'
import { nextTick } from 'vue'
import TextEditor from '../src/components/files/TextEditor.vue'
import {
  type BaseOptions,
  changeBase,
  editorBase,
  indentOf,
  keyboardHeight,
  languageOf,
  mountInShadow,
  placeAfter,
  selectionAfter,
} from '../src/files/edit/editor'
import { openEdit } from '../src/files/edit/edits'
import { findEntry, setContent, textOf } from '../src/files/edit/entry'
import { fileTabEntry, resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs, setWrap } from '../src/files/textPrefs'
import { session } from '../src/session'
import { useTheme } from '../src/theme'
import { arrive, fakeFile } from './edit-helpers'
import { filesChanged, numbered, openEvents } from './file-tab-helpers'
import { useFakeCore } from './harness'
import { fakeResizes } from './resize-helpers'

useFakeCore()

afterEach(() => {
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

describe('the shared setup', () => {
  function show(text: string, over: Partial<BaseOptions> = {}) {
    const host = document.body.appendChild(document.createElement('div'))
    const root = mountInShadow(host)
    const options = { dark: true, wrap: false, readOnly: false, language: null, ...over }
    const view = new EditorView({
      state: EditorState.create({ doc: text, extensions: [editorBase(options)] }),
      root,
      parent: root,
    })
    return { host, root, view }
  }

  it('lives in an open shadow root and adds no style to the page (V1)', () => {
    const before = document.head.querySelectorAll('style').length
    const { host, root } = show('one\ntwo')
    expect(host.shadowRoot).toBe(root)
    expect(mountInShadow(host)).toBe(root)
    expect(root.querySelector('.cm-content')!.textContent).toContain('one')
    expect(host.querySelector('.cm-content')).toBeNull()
    expect(document.head.querySelectorAll('style')).toHaveLength(before)
    expect(root.querySelector('style')).toBeNull()
    expect(root.adoptedStyleSheets).toHaveLength(1)
    const numbers = [...root.querySelectorAll('.cm-lineNumbers .cm-gutterElement')]
    expect(numbers.map((n) => n.textContent)).toEqual(expect.arrayContaining(['1', '2']))
  })

  it('can be read only, and wrap its lines, without being made again (V1)', () => {
    const { root, view } = show('one')
    const content = root.querySelector('.cm-content')!
    expect(content.getAttribute('contenteditable')).toBe('true')
    expect(content.classList).not.toContain('cm-lineWrapping')

    view.dispatch({ effects: [changeBase('readOnly', true), changeBase('wrap', true)] })
    expect(root.querySelector('.cm-content')).toBe(content)
    expect(content.getAttribute('contenteditable')).toBe('false')
    expect(content.getAttribute('tabindex')).toBe('0')
    expect(view.state.readOnly).toBe(true)
    expect(content.classList).toContain('cm-lineWrapping')

    view.dispatch({ effects: [changeBase('readOnly', false), changeBase('wrap', false)] })
    expect(content.getAttribute('contenteditable')).toBe('true')
    expect(content.classList).not.toContain('cm-lineWrapping')
  })

  it.each([
    ['config.json', '{"a": 1}'],
    ['a.ts', 'const x = 1'],
    ['a.py', 'def f(): pass'],
    ['Dockerfile', 'FROM alpine'],
  ])('highlights %s (V2)', async (name, text) => {
    const language = await languageOf(name)
    expect(language).not.toBeNull()
    const { root, view } = show(text)
    expect(root.querySelector('.cm-line span[class]')).toBeNull()
    view.dispatch({ effects: changeBase('language', language) })
    expect(root.querySelector('.cm-line span[class]')).not.toBeNull()
    expect(view.state.doc.toString()).toBe(text)
  })

  it.each(['Makefile', 'app.log', '.env'])('has no language for %s (V2)', async (name) => {
    expect(await languageOf(name)).toBeNull()
  })

  it('goes on without a language whose code cannot be loaded (V2)', async () => {
    const json = LanguageDescription.matchFilename(languages, 'a.json')!
    vi.spyOn(json, 'load').mockRejectedValue(new TypeError('Failed to fetch'))
    expect(await languageOf('a.json')).toBeNull()
  })
})

const PATH = '/w/a.txt'

describe('the editor', () => {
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
    vi.useRealTimers()
  })

  /** The editor of a file already read, as its frame shows it. */
  async function open(path = PATH, line?: number) {
    const doc = openEdit('local', path)
    await arrive()
    const w = mount(TextEditor, { props: { machine: 'local', path, line }, attachTo: document.body })
    mounted.push(w)
    await arrive()
    return { doc, w }
  }
  const close = (w: VueWrapper) => {
    mounted = mounted.filter((x) => x !== w)
    w.unmount()
  }
  const inside = (w: VueWrapper, selector: string) =>
    (w.element as HTMLElement).shadowRoot!.querySelector<HTMLElement>(selector)
  const viewOf = (w: VueWrapper) => EditorView.findFromDOM(inside(w, '.cm-content')!)!
  const type = (view: EditorView, at: number, insert: string) =>
    view.dispatch({
      changes: { from: at, insert },
      selection: { anchor: at + insert.length },
      userEvent: 'input.type',
    })
  const key = (w: VueWrapper, init: KeyboardEventInit & { keyCode: number }) =>
    inside(w, '.cm-content')!.dispatchEvent(
      new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }),
    )
  const undoKey = (w: VueWrapper) => key(w, { key: 'z', ctrlKey: true, keyCode: 90 })
  async function pause() {
    await vi.advanceTimersByTimeAsync(1000)
    await arrive()
  }
  /** Without a layout every line is as high as CodeMirror first guesses. */
  function lineTop(view: EditorView, n: number) {
    // A measuring still to come would change the guess.
    view.lineBlockAtHeight(0)
    return view.lineBlockAt(view.state.doc.line(n).from).top
  }
  const lastScroll = (spy: MockInstance<typeof EditorView.scrollIntoView>) => spy.mock.calls.at(-1)

  it('hands what is typed to the file, saved a second later; a moved cursor is not (V3)', async () => {
    const file = fakeFile(PATH, 'one\ntwo\n')
    const { doc, w } = await open()
    const view = viewOf(w)
    view.dispatch({ selection: { anchor: 3 } })
    await pause()
    expect(file.saves).toHaveLength(0)
    expect(doc.status).toBeNull()

    type(view, 3, '!')
    expect(doc.text()).toBe('one!\ntwo\n')
    await vi.advanceTimersByTimeAsync(999)
    expect(file.saves).toHaveLength(0)
    await pause()
    expect(file.saves).toHaveLength(1)
    expect(file.text).toBe('one!\ntwo\n')
  })

  it('an empty file can be typed in (V3)', async () => {
    const file = fakeFile(PATH, '')
    const { w } = await open()
    type(viewOf(w), 0, 'x')
    await pause()
    expect(file.text).toBe('x')
  })

  it('saves at once when it goes; coming back, everything is as it was (V4)', async () => {
    const file = fakeFile(PATH, numbered(300))
    const { doc, w } = await open()
    type(viewOf(w), 4, 'abc')
    viewOf(w).scrollDOM.scrollTop = lineTop(viewOf(w), 101) + 5
    close(w)
    expect(file.saves).toHaveLength(1)
    await arrive()
    expect(fileTabEntry('local', PATH).scroll).toEqual({ line: 100, offset: 5 })

    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    const { w: again } = await open()
    const view = viewOf(again)
    expect(view.state.doc.line(1).text).toBe('lineabc 1')
    expect(view.state.selection.main.head).toBe(7)
    expect(lastScroll(scroll)).toEqual([
      view.state.doc.line(101).from,
      expect.objectContaining({ y: 'start', yMargin: -5 }),
    ])
    undoKey(again)
    expect(doc.text()).toBe(numbered(300))
  })

  it('made again, it is as things are now, not as they were (V4)', async () => {
    const file = fakeFile(PATH, 'one')
    openEvents()
    const { doc, w } = await open()
    viewOf(w).dispatch({ selection: { anchor: 2 } })
    expect(viewOf(w).state.facet(EditorView.darkTheme)).toBe(true)
    close(w)
    file.writable = false
    file.touch()
    filesChanged(PATH)
    await pause()
    expect(doc.readonly).toBe('denied')
    setWrap(true)
    useTheme().value = 'light'
    onTestFinished(() => void (useTheme().value = 'monokai'))
    const { w: again } = await open()
    const content = inside(again, '.cm-content')!
    expect(content.getAttribute('contenteditable')).toBe('false')
    expect(viewOf(again).state.readOnly).toBe(true)
    expect(content.classList).toContain('cm-lineWrapping')
    expect(viewOf(again).state.facet(EditorView.darkTheme)).toBe(false)
  })

  it('Ctrl+Z after a save takes it back, and that is saved too (V6)', async () => {
    const file = fakeFile(PATH, 'one')
    const { w } = await open()
    type(viewOf(w), 3, '!')
    await pause()
    expect(file.text).toBe('one!')
    undoKey(w)
    expect(viewOf(w).state.doc.toString()).toBe('one')
    await pause()
    expect(file.text).toBe('one')
  })

  it('goes to the line asked for, marked, once for each (V7)', async () => {
    fakeFile(PATH, numbered(300))
    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    const { w } = await open(PATH, 20)
    const marked = () => inside(w, '.cm-line.cm-marked')?.textContent
    const start = (n: number) => viewOf(w).state.doc.line(n).from
    expect(lastScroll(scroll)).toEqual([start(20), { y: 'start', yMargin: 60 }])
    expect(marked()).toBe('line 20')
    expect(inside(w, '.cm-gutterElement.cm-marked')!.textContent).toBe('20')

    await w.setProps({ line: 5 })
    expect(lastScroll(scroll)).toEqual([start(5), { y: 'start', yMargin: 60 }])
    expect(marked()).toBe('line 5')

    await w.setProps({ line: 999 })
    expect(lastScroll(scroll)).toEqual([
      viewOf(w).state.doc.length,
      expect.objectContaining({ y: 'end' }),
    ])
    expect(inside(w, '.cm-marked')).toBeNull()

    await w.setProps({ line: 7 })
    viewOf(w).scrollDOM.scrollTop = lineTop(viewOf(w), 50)
    close(w)
    const { w: again } = await open(PATH, 7)
    expect(lastScroll(scroll)).toEqual([viewOf(again).state.doc.line(50).from, expect.objectContaining({ yMargin: -0 })])
    expect(inside(again, '.cm-marked')).toBeNull()
  })

  it('keeps the line at the top where it was as its width changes, once lines wrap (PRD-42 V21)', async () => {
    const { resized, frame } = fakeResizes()
    let width = 800
    let scrollbar = 0
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(() => width)
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(() => width - scrollbar)
    fakeFile(PATH, numbered(300))
    const { w } = await open()
    const view = viewOf(w)
    const { scrollDOM } = view
    const scrollTo = (y: number) => {
      scrollDOM.scrollTop = y
      scrollDOM.dispatchEvent(new Event('scroll'))
      frame()
    }
    resized()
    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    scrollTo(lineTop(view, 101) + 5)
    width = 400
    resized()
    expect(scroll).not.toHaveBeenCalled()

    setWrap(true)
    await nextTick()
    frame()
    scrollTo(lineTop(view, 101) + 5)
    for (width of [300, 200]) {
      // As the browser may, before the change of width is told.
      scrollTo(lineTop(view, 150))
      resized()
      expect(lastScroll(scroll)).toEqual([
        view.state.doc.line(101).from,
        expect.objectContaining({ y: 'start', yMargin: -5 }),
      ])
    }
    expect(scroll).toHaveBeenCalledTimes(2)
    // Only a scrollbar came, with what was pasted.
    scrollbar = 7
    resized()
    expect(scroll).toHaveBeenCalledTimes(2)
  })

  it('shows what others wrote, the same line at the top and the cursor inside it (V8)', async () => {
    const file = fakeFile(PATH, numbered(300))
    openEvents()
    const { doc, w } = await open()
    const view = viewOf(w)
    view.dispatch({ selection: { anchor: view.state.doc.length } })
    view.scrollDOM.scrollTop = lineTop(view, 41) + 3
    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    file.set(`new\n${numbered(99)}`)
    filesChanged(PATH)
    await pause()
    expect(doc.rev).toBe(1)
    expect(viewOf(w)).toBe(view)
    expect(view.state.doc.toString()).toBe(file.text)
    expect(lastScroll(scroll)).toEqual([
      view.state.doc.line(41).from,
      expect.objectContaining({ y: 'start', yMargin: -3 }),
    ])
    expect(view.state.selection.main.head).toBe(file.text.length)

    // Loaded content is not something to undo, and what is typed after it goes on as before.
    undoKey(w)
    expect(view.state.doc.toString()).toBe(file.text)
    type(view, 0, 'x')
    await pause()
    expect(file.text.startsWith('xnew\n')).toBe(true)
  })

  it('read again twice before anything is drawn, it stays at the same line (V8)', async () => {
    fakeFile(PATH, numbered(300))
    const { w } = await open()
    const view = viewOf(w)
    const { scrollDOM } = view
    // CodeMirror scrolls nothing in an editor without a height, and measures the lines drawn.
    vi.spyOn(scrollDOM, 'clientHeight', 'get').mockReturnValue(560)
    const real = Element.prototype.getBoundingClientRect
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
      const line = this.classList.contains('cm-line')
      return line ? new DOMRect(0, 0, 100, view.defaultLineHeight) : real.call(this)
    })
    scrollDOM.scrollTop = lineTop(view, 250) + 3
    const scroll = vi.spyOn(EditorView, 'scrollIntoView')
    const readAgain = async (text: string) => {
      setContent(findEntry('local', PATH)!, textOf(text), text)
      await nextTick()
    }
    // The clock stands still, and with it the frames, as on a hidden page.
    await readAgain(`${numbered(300)}more`)
    // The browser holds the place back while the lines are thought to be lower than they are.
    scrollDOM.scrollTop = 100
    await readAgain(`${numbered(300)}still more`)
    expect(scroll).toHaveBeenCalledTimes(2)
    expect(lastScroll(scroll)).toEqual([
      view.state.doc.line(250).from,
      expect.objectContaining({ y: 'start', yMargin: -3 }),
    ])
  })

  it('a save changes nothing in the editor (V9)', async () => {
    const file = fakeFile(PATH, 'one')
    const { doc, w } = await open()
    const view = viewOf(w)
    type(view, 3, '!')
    const updates = vi.spyOn(view, 'update')
    const replaced = vi.spyOn(view, 'setState')
    const release = file.holdSaves()
    await pause()
    expect(doc.status).toBe('saving')
    release()
    await arrive()
    expect(doc.status).toBe('saved')
    expect(updates).not.toHaveBeenCalled()
    expect(replaced).not.toHaveBeenCalled()
  })

  it('keeps the cursor above a phone keyboard, and never brings it up (V19)', async () => {
    const viewport = Object.assign(new EventTarget(), { height: 768, offsetTop: 0 })
    Object.defineProperty(window, 'visualViewport', { configurable: true, value: viewport })
    vi.stubGlobal('innerHeight', 768)
    try {
      fakeFile(PATH, numbered(300))
      const resize = async (height: number) => {
        viewport.height = height
        viewport.dispatchEvent(new Event('resize'))
        await arrive()
      }
      const first = await open()
      expect(document.activeElement).toBe(document.body)
      close(first.w)
      const { w } = await open()
      expect(document.activeElement).toBe(document.body)

      const host = w.element as HTMLElement
      const scroll = vi.spyOn(EditorView, 'scrollIntoView')
      expect(host.style.paddingBottom).toBe('0px')
      await resize(700)
      expect(host.style.paddingBottom).toBe('68px')
      expect(scroll).not.toHaveBeenCalled()
      await resize(768)

      viewOf(w).dispatch({ selection: { anchor: 40 } })
      viewOf(w).focus()
      await resize(400)
      expect(host.style.paddingBottom).toBe('368px')
      expect(scroll.mock.calls).toEqual([[40]])
      await resize(768)
      expect(host.style.paddingBottom).toBe('0px')
      expect(scroll).toHaveBeenCalledTimes(1)
    } finally {
      vi.unstubAllGlobals()
      delete (window as { visualViewport?: unknown }).visualViewport
    }
  })

  it('indents with Tab as the file does (V3)', async () => {
    fakeFile(PATH, 'a\n\tb\n')
    const { doc, w } = await open()
    key(w, { key: 'Tab', keyCode: 9 })
    expect(doc.text()).toBe('\ta\n\tb\n')
    key(w, { key: 'Tab', shiftKey: true, keyCode: 9 })
    expect(doc.text()).toBe('a\n\tb\n')
  })

  it('a file without colors is edited like any other (V2)', async () => {
    const json = LanguageDescription.matchFilename(languages, 'a.json')!
    vi.spyOn(json, 'load').mockRejectedValue(new TypeError('Failed to fetch'))
    for (const path of ['/w/Makefile', '/w/app.log', '/w/.env', '/w/a.json']) {
      const file = fakeFile(path, 'a: 1')
      const { w } = await open(path)
      expect(inside(w, '.cm-line span[class]'), path).toBeNull()
      type(viewOf(w), 0, 'x')
      await pause()
      expect(file.text, path).toBe('xa: 1')
    }
  })

  it('colors come once the language is loaded (V2)', async () => {
    fakeFile('/w/a.json', '{"a": 1}')
    const { w } = await open('/w/a.json')
    vi.useRealTimers()
    await vi.waitFor(() => expect(inside(w, '.cm-line span[class]')).not.toBeNull())
  })
})

describe('where things are after others changed the file (V8)', () => {
  const lines = (n: number) => Text.of(Array.from({ length: n }, (_, i) => `line ${i}`))
  const top = { line: 40, offset: 3 }

  it('a change below what is seen moves nothing', () => {
    expect(placeAfter(top, lines(100).append(Text.of(['', 'more'])))).toEqual(top)
  })
  it('one above or within it keeps the line at the top', () => {
    expect(placeAfter(top, Text.of(['new', '']).append(lines(100)))).toEqual(top)
  })
  it('without that line any more the end shows', () => {
    expect(placeAfter(top, lines(41))).toEqual(top)
    expect(placeAfter(top, lines(40))).toBe('end')
  })

  it('the cursor stays at its line and column, as near as there is', () => {
    const before = Text.of(['one', 'two', 'three'])
    const moved = (anchor: number, head: number, after: Text) => {
      const { main } = selectionAfter(EditorSelection.single(anchor, head), before, after)
      return [main.anchor, main.head]
    }
    // In `two` and `three`.
    expect(moved(5, 12, Text.of(['1', 'two', 'three']))).toEqual([3, 10])
    expect(moved(5, 12, Text.of(['one', 't']))).toEqual([5, 5])
    expect(moved(5, 12, Text.empty)).toEqual([0, 0])
  })
})

it('a keyboard covers what is below the visual viewport (V19)', () => {
  expect(keyboardHeight(800, { offsetTop: 0, height: 500 })).toBe(300)
  expect(keyboardHeight(800, { offsetTop: 100, height: 500 })).toBe(200)
  expect(keyboardHeight(800, { offsetTop: 0, height: 810 })).toBe(0)
})

it('one step of indentation is what the first indented line has, or two spaces', () => {
  const of = (text: string) => indentOf(Text.of(text.split('\n')))
  expect(of('a\n    b\n\tc')).toBe('    ')
  expect(of('a\n   \n\tb')).toBe('\t')
  expect(of('a\n\t\tb')).toBe('\t')
  expect(of('/**\n * Hi\n */\nclass A {\n    b')).toBe('    ')
  expect(of('a\nb')).toBe('  ')
})
