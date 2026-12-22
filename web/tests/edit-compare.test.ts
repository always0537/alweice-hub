// Comparing what was typed with what others wrote (PRD-40), in place of the editor.
import { EditorView } from '@codemirror/view'
import { describe, expect, it, vi } from 'vitest'
import { setWrap } from '../src/files/textPrefs'
import { useTheme } from '../src/theme'
import { type FakeFile, fakeFile } from './edit-helpers'
import {
  button,
  has,
  heard,
  inEditor,
  open,
  PATH,
  press,
  rowsOf,
  useEditViews,
  type View,
  viewOf,
} from './edit-view-helpers'
import { setScreenWidth } from './harness'

useEditViews()

const CHANGED = 'This file was changed while you were editing.'
const COMPARING = [CHANGED, 'Back to editing', 'Keep mine', 'Use theirs']

const root = (w: View) => w.get('[data-test=compare-host]').element.shadowRoot!
const all = (w: View, selector: string) => [...root(w).querySelectorAll<HTMLElement>(selector)]
const textsOf = (w: View, selector: string) => all(w, selector).map((x) => x.textContent)
const editors = (w: View) => all(w, '.cm-editor').map((x) => EditorView.findFromDOM(x)!)
/** What is shown of the disk: on the right, or as the one text there is. */
const onDisk = (w: View) => editors(w).at(-1)!.state.doc.toString()

/** `two` made `mine` in the editor, the cursor after it, then others make `theirs` of it. */
async function conflict(): Promise<{ file: FakeFile } & Awaited<ReturnType<typeof open>>> {
  const file = fakeFile(PATH, 'one\ntwo\nthree')
  const opened = await open()
  viewOf(opened.w).dispatch({
    changes: { from: 4, to: 7, insert: 'mine' },
    selection: { anchor: 8 },
    userEvent: 'input.type',
  })
  file.set('one\ntheirs\nthree')
  await heard()
  return { file, ...opened }
}
async function compared() {
  const made = await conflict()
  await press(made.w, 'edit-compare')
  return made
}

describe('Compare', () => {
  it('reads the disk, and shows it in place of the editor (V8)', async () => {
    const { file, w } = await conflict()
    const release = file.holdReads()
    const reads = file.reads.length
    await press(w, 'edit-compare')
    expect(file.reads).toHaveLength(reads + 1)
    expect(has(w, 'text-editor')).toBe(false)
    expect(w.get('[data-test=compare-view]').text()).toBe('Loading…')
    expect(document.activeElement).toBe(button(w, 'edit-back'))
    expect(rowsOf(w)).toEqual([COMPARING])
    // Nothing of the disk was seen that could be decided about.
    expect(button(w, 'edit-keep-mine').disabled).toBe(true)
    release()
    await vi.advanceTimersByTimeAsync(0)
    expect(onDisk(w)).toBe('one\ntheirs\nthree')
    expect(document.activeElement).toBe(button(w, 'edit-back'))
    expect(button(w, 'edit-keep-mine').disabled).toBe(false)
  })

  it('left before the disk was read draws nothing (V8)', async () => {
    const { file, w } = await conflict()
    const release = file.holdReads()
    await press(w, 'edit-compare')
    await press(w, 'edit-back')
    release()
    await vi.advanceTimersByTimeAsync(0)
    expect(has(w, 'compare-view')).toBe(false)
    expect(inEditor(w)).toBe(true)
  })

  it('is side by side: mine on the left, the disk on the right (V9)', async () => {
    const { w } = await compared()
    const sides = w.get('[data-test=compare-sides]')
    expect(sides.findAll('span').map((x) => x.text())).toEqual(['Mine', 'On disk'])
    expect(editors(w).map((v) => v.state.doc.toString())).toEqual([
      'one\nmine\nthree',
      'one\ntheirs\nthree',
    ])
    for (const v of editors(w)) {
      expect(v.state.readOnly).toBe(true)
      expect(v.contentDOM.getAttribute('contenteditable')).toBe('false')
    }
    expect(textsOf(w, '.cm-merge-a .cm-changedLine')).toEqual(['mine'])
    expect(textsOf(w, '.cm-merge-b .cm-changedLine')).toEqual(['theirs'])
    expect(all(w, 'button')).toEqual([])
  })

  it('is one column on a narrow screen: mine above what the disk has (V10)', async () => {
    setScreenWidth(400)
    const { w } = await compared()
    expect(editors(w)).toHaveLength(1)
    expect(textsOf(w, '.cm-line, .cm-deletedLine')).toEqual(['one', 'mine', 'theirs', 'three'])
    expect(textsOf(w, '.cm-deletedChunk')).toEqual(['mine'])
    expect(textsOf(w, '.cm-changedLine')).toEqual(['theirs'])
    const sides = w.get('[data-test=compare-sides]').findAll('span')
    expect(sides.map((x) => x.text())).toEqual(['Mine', 'On disk'])
    expect(sides[0]!.classes()).toContain('bg-del')
    expect(sides[1]!.classes()).toContain('bg-add')
    // jsdom does not work out the styles of a shadow root.
    const styles = editors(w)[0]!.state.facet(EditorView.styleModule).map((m) => m.getRules()).join('\n')
    expect(styles).toMatch(/\.cm-deletedChunk \{background-color: var\(--del\);/)
    expect(styles).toMatch(/\.cm-merge-b \.cm-changedLine \{background-color: var\(--add\);/)
    expect(all(w, 'button')).toEqual([])
    expect(editors(w)[0]!.state.readOnly).toBe(true)
  })

  it('changes between the two with the width of the screen (V9, V10)', async () => {
    let changed = () => {}
    const screen = {
      matches: true,
      addEventListener: (_: string, fn: () => void) => (changed = fn),
      removeEventListener: () => {},
    }
    const real = window.matchMedia
    vi.spyOn(window, 'matchMedia').mockImplementation((query) =>
      query === '(min-width: 761px)' ? (screen as unknown as MediaQueryList) : real(query),
    )
    const { w } = await compared()
    expect(editors(w)).toHaveLength(2)
    screen.matches = false
    changed()
    await vi.advanceTimersByTimeAsync(0)
    expect(editors(w)).toHaveLength(1)
    screen.matches = true
    changed()
    await vi.advanceTimersByTimeAsync(0)
    expect(editors(w)).toHaveLength(2)
  })

  it('looks like the editor: its theme and its wrapping', async () => {
    const { w } = await compared()
    const both = () => editors(w)
    expect(both().map((v) => v.state.facet(EditorView.darkTheme))).toEqual([true, true])
    useTheme().value = 'light'
    setWrap(true)
    await vi.advanceTimersByTimeAsync(0)
    expect(both().map((v) => v.state.facet(EditorView.darkTheme))).toEqual([false, false])
    for (const v of both()) expect(v.contentDOM.classList).toContain('cm-lineWrapping')
    useTheme().value = 'monokai'
  })

  it('colors both by the name of the file', async () => {
    const file = fakeFile('/w/a.json', '{"a": 1}')
    const { w } = await open('local', '/w/a.json')
    viewOf(w).dispatch({ changes: { from: 6, to: 7, insert: '2' }, userEvent: 'input.type' })
    file.set('{"a": 3}')
    await heard('/w/a.json')
    vi.useRealTimers()
    setScreenWidth(400)
    button(w, 'edit-compare').click()
    await vi.waitFor(() => {
      expect(all(w, '.cm-line span[class^="ͼ"]')).not.toEqual([])
      expect(all(w, '.cm-deletedLine span[class^="ͼ"]')).not.toEqual([])
    })
  })

  it('Back to editing: the editor as it was, nothing saved (V11)', async () => {
    const { file, w } = await compared()
    await press(w, 'edit-back')
    expect(has(w, 'compare-view')).toBe(false)
    expect(inEditor(w)).toBe(true)
    expect(viewOf(w).state.selection.main.head).toBe(8)
    expect(viewOf(w).state.doc.toString()).toBe('one\nmine\nthree')
    expect(rowsOf(w)).toEqual([[CHANGED, 'Compare', 'Keep mine', 'Use theirs']])
    expect(file.saves).toHaveLength(0)
  })
})
