// The text editor (PRD-40): CodeMirror in a shadow root, and what it hands to and takes from the
// file's `EditDoc`. jsdom has no layout: where it scrolls to is seen in what is asked of
// CodeMirror, not on the screen.
import { LanguageDescription } from '@codemirror/language'
import { languages } from '@codemirror/language-data'
import { EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { type BaseOptions, changeBase, editorBase, languageOf, mountInShadow } from '../src/files/edit/editor'
import { useFakeCore } from './harness'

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
