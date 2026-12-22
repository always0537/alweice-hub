// Comparing what was typed with what others wrote (PRD-40), in place of the editor.
import { EditorView } from '@codemirror/view'
import { describe, expect, it, vi } from 'vitest'
import { setKept } from '../src/files/edit/draftHooks'
import { setWrap } from '../src/files/textPrefs'
import { useTheme } from '../src/theme'
import { arrive, type FakeFile, fakeFile } from './edit-helpers'
import {
  button,
  has,
  heard,
  inEditor,
  machine,
  open,
  PATH,
  pause,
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
async function conflict(m = 'local'): Promise<{ file: FakeFile } & Awaited<ReturnType<typeof open>>> {
  const file = fakeFile(PATH, 'one\ntwo\nthree', {}, m)
  const opened = await open(m)
  viewOf(opened.w).dispatch({
    changes: { from: 4, to: 7, insert: 'mine' },
    selection: { anchor: 8 },
    userEvent: 'input.type',
  })
  file.set('one\ntheirs\nthree')
  // Another machine's events have a socket of their own: there the save finds out.
  if (m === 'local') await heard()
  else await pause()
  return { file, ...opened }
}
async function compared(m = 'local') {
  const made = await conflict(m)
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

describe('while comparing', () => {
  it('shows what others write next, which Keep mine then is about (V12)', async () => {
    const { file, w, doc } = await compared()
    const scroller = () => all(w, '.cm-mergeView')[0]!
    scroller().scrollTop = 40
    file.set('one\nnewer\nthree')
    await heard()
    expect(onDisk(w)).toBe('one\nnewer\nthree')
    expect(textsOf(w, '.cm-merge-b .cm-changedLine')).toEqual(['newer'])
    expect(all(w, '.cm-mergeView')).toHaveLength(1)
    expect(scroller().scrollTop).toBe(40)
    const { hash } = file
    const keep = vi.spyOn(doc, 'keepMine')
    await press(w, 'edit-keep-mine')
    expect(keep).toHaveBeenCalledExactlyOnceWith(hash)
    expect(file.text).toBe('one\nmine\nthree')
  })

  it('Keep mine is about what is shown, not about what is still being read (V12)', async () => {
    const { file, w, doc } = await compared()
    const shown = file.hash
    let release = () => {}
    const real = doc.theirs
    vi.spyOn(doc, 'theirs').mockImplementation(async () => {
      await new Promise<void>((resolve) => (release = resolve))
      return real()
    })
    file.set('one\nnewer\nthree')
    await heard()
    expect(doc.theirsHash).toBe(file.hash)
    expect(onDisk(w)).toBe('one\ntheirs\nthree')
    const keep = vi.spyOn(doc, 'keepMine')
    await press(w, 'edit-keep-mine')
    expect(keep).toHaveBeenCalledExactlyOnceWith(shown)
    expect(file.text).toBe('one\nnewer\nthree')
    release()
    await arrive()
    expect(onDisk(w)).toBe('one\nnewer\nthree')
  })

  it('an answer that comes after a newer one is not shown (V12)', async () => {
    const { w, doc } = await conflict()
    const answers: ((text: string) => void)[] = []
    vi.spyOn(doc, 'theirs').mockImplementation(
      () => new Promise((resolve) => answers.push((text) => resolve({ text, hash: `h-${text}` }))),
    )
    await press(w, 'edit-compare')
    doc.theirsHash = 'h-newer'
    await arrive()
    expect(answers).toHaveLength(2)
    answers[1]!('newer')
    await arrive()
    answers[0]!('older')
    await arrive()
    expect(onDisk(w)).toBe('newer')
  })

  it('changed as Keep mine is pressed: left alone, and shown (V13)', async () => {
    const { file, w } = await compared()
    file.set('one\nunseen\nthree')
    await press(w, 'edit-keep-mine')
    expect(file.text).toBe('one\nunseen\nthree')
    expect(onDisk(w)).toBe('one\nunseen\nthree')
    expect(rowsOf(w)).toEqual([COMPARING])
    await press(w, 'edit-keep-mine')
    expect(file.text).toBe('one\nmine\nthree')
  })

  it.each([
    ['DISK_FULL', undefined, 'Could not save: disk is full'],
    ['UNENCODABLE', '😀', 'UTF-8 can\'t store "😀".'],
  ])('Keep mine that fails (%s) says why, and can be pressed again (V13)', async (code, detail, why) => {
    const { file, w } = await compared()
    file.failSaves(code, 400, detail)
    await press(w, 'edit-keep-mine')
    expect(rowsOf(w)).toEqual([COMPARING, [why]])
    expect(onDisk(w)).toBe('one\ntheirs\nthree')
    for (const name of ['edit-back', 'edit-keep-mine', 'edit-use-theirs']) {
      expect(button(w, name).disabled, name).toBe(false)
    }
    file.failSaves(null)
    await press(w, 'edit-keep-mine')
    expect(file.text).toBe('one\nmine\nthree')
    expect(has(w, 'compare-view')).toBe(false)
  })

  it.each([
    ['edit-keep-mine', 'one\nmine\nthree'],
    ['edit-use-theirs', 'one\ntheirs\nthree'],
  ])('%s goes back to the editor once it is done (V14)', async (name, text) => {
    const { file, w } = await compared()
    // As a browser that gives a button clicked no focus.
    ;(document.activeElement as HTMLElement).blur()
    button(w, name).click()
    await arrive()
    expect(file.text).toBe(text)
    expect(has(w, 'compare-view')).toBe(false)
    expect(has(w, 'edit-bar')).toBe(false)
    expect(viewOf(w).state.doc.toString()).toBe(text)
    expect(inEditor(w)).toBe(true)
  })
})

describe('when there is nothing to compare any more', () => {
  it.each([
    ['deleted', (file: FakeFile) => file.remove(), 'deleted'],
    ['as it was again', (file: FakeFile) => file.set('one\ntwo\nthree'), undefined],
  ])('the file %s: the editor is back (V15)', async (_, change, kind) => {
    const { file, w, doc } = await compared()
    change(file)
    await heard()
    expect(doc.notice?.kind).toBe(kind)
    expect(has(w, 'compare-view')).toBe(false)
    expect(inEditor(w)).toBe(true)
  })

  it('its machine offline: the editor is back, and stays when the machine is (V15)', async () => {
    await machine()
    const { w } = await compared('m1')
    expect(has(w, 'compare-view')).toBe(true)
    await machine({ state: 'offline' })
    expect(has(w, 'compare-view')).toBe(false)
    expect(inEditor(w)).toBe(true)
    await machine()
    expect(rowsOf(w)).toEqual([[CHANGED, 'Compare', 'Keep mine', 'Use theirs']])
    expect(has(w, 'compare-view')).toBe(false)
  })

  it('it does not take the focus from elsewhere (V15)', async () => {
    const { file, w } = await compared()
    const other = document.body.appendChild(document.createElement('input'))
    other.focus()
    file.remove()
    await heard()
    expect(has(w, 'compare-view')).toBe(false)
    expect(document.activeElement).toBe(other)
  })

  it('words the browser cannot keep are no reason to close it (V15)', async () => {
    const { w } = await compared()
    setKept('local', PATH, false)
    await arrive()
    expect(rowsOf(w)[1]).toEqual(COMPARING)
    expect(has(w, 'compare-view')).toBe(true)
    expect(document.activeElement).toBe(button(w, 'edit-back'))
  })

  it('it is still there in a tab come back to, unless that ended meanwhile (V15)', async () => {
    const { file, w } = await compared()
    w.unmount()
    file.set('one\nnewer\nthree')
    await heard()
    const { w: again } = await open()
    expect(onDisk(again)).toBe('one\nnewer\nthree')
    again.unmount()
    file.remove()
    await heard()
    file.set('one\nback\nthree')
    await heard()
    const { w: last } = await open()
    expect(rowsOf(last)[0]![0]).toBe(CHANGED)
    expect(has(last, 'compare-view')).toBe(false)
  })
})

describe('the disk cannot be read', () => {
  it('says so, and reads again when asked (V16)', async () => {
    const { file, w } = await conflict()
    file.failReads('IO')
    await press(w, 'edit-compare')
    expect(w.get('[data-test=compare-error]').text()).toBe('Cannot read this file.')
    expect(button(w, 'compare-retry').textContent).toContain('Retry')
    expect(has(w, 'compare-host')).toBe(false)
    expect(button(w, 'edit-keep-mine').disabled).toBe(true)
    // Nothing was to be saved: the bar does not say that it could not be.
    expect(rowsOf(w)).toEqual([COMPARING])
    file.failReads(null)
    await press(w, 'compare-retry')
    expect(rowsOf(w)).toEqual([COMPARING])
    expect(has(w, 'compare-error')).toBe(false)
    expect(onDisk(w)).toBe('one\ntheirs\nthree')
    expect(button(w, 'edit-keep-mine').disabled).toBe(false)
  })

  it('why Keep mine fails after that is still said (V13, V16)', async () => {
    const { file, w } = await conflict()
    file.failReads('IO')
    await press(w, 'edit-compare')
    await press(w, 'edit-back')
    file.failReads('IN_USE')
    await press(w, 'edit-keep-mine')
    const why = ['Could not save: in use by another program']
    expect(rowsOf(w)).toEqual([[CHANGED, 'Compare', 'Keep mine', 'Use theirs'], why])
    file.failReads(null)
    file.failSaves('DISK_FULL', 507)
    await press(w, 'edit-compare')
    await press(w, 'edit-keep-mine')
    expect(rowsOf(w)).toEqual([COMPARING, ['Could not save: disk is full']])
  })

  it('an empty file is not one that cannot be read (V16)', async () => {
    const { file, w } = await conflict()
    file.set('')
    await heard()
    await press(w, 'edit-compare')
    expect(has(w, 'compare-error')).toBe(false)
    expect(onDisk(w)).toBe('')
  })
})
