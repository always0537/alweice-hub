// What every CodeMirror view of a file shares (PRD-40): the shadow root it lives in, its look and
// its language.
//
// The Hub's CSP blocks the `<style>` CodeMirror puts into a page. In a shadow root it uses
// `adoptedStyleSheets`, which the CSP allows: every `EditorView` must get
// `root: mountInShadow(host)`. The page's CSS does not reach in there, only its variables do.
import {
  HighlightStyle,
  LanguageDescription,
  type LanguageSupport,
  syntaxHighlighting,
} from '@codemirror/language'
import { languages } from '@codemirror/language-data'
import {
  Compartment,
  EditorSelection,
  EditorState,
  type Extension,
  RangeSet,
  StateEffect,
  StateField,
  type Text,
} from '@codemirror/state'
import {
  Decoration,
  EditorView,
  gutterLineClass,
  GutterMarker,
  lineNumbers,
} from '@codemirror/view'
import { tags } from '@lezer/highlight'
import type { InjectionKey } from 'vue'

/** The shadow root of `host`; a host can only ever have one, so the one there is used again. */
export function mountInShadow(host: HTMLElement): ShadowRoot {
  return host.shadowRoot ?? host.attachShadow({ mode: 'open' })
}

/**
 * Puts the focus into the editor of the frame, its cursor where it was, once what is changing is
 * drawn; nothing while something else is shown in its place.
 */
export const focusEditorKey: InjectionKey<() => void> = Symbol('focusEditor')

/**
 * Asks to be told how much higher (or lower, when negative) what is above the middle of the frame
 * became, in px: what is shown there then scrolls as much, so that what is being read stays where
 * it is on the screen. Returns what ends it.
 */
export const onBarsShiftKey: InjectionKey<(fn: (delta: number) => void) => () => void> =
  Symbol('onBarsShift')

/**
 * Scrolls `el` by `delta`, for `onBarsShift`, and returns where it is then. `knownTop`: its
 * `scrollTop` as the last scroll event, or a shift, left it.
 */
export function shiftScroll(el: HTMLElement, delta: number, knownTop: number): number {
  let from = el.scrollTop
  // With more room at the end of the text the browser has scrolled back by itself already, by up
  // to all of it, and its event for that is still to come.
  if (delta < 0 && from >= el.scrollHeight - el.clientHeight - 1) {
    from = Math.min(Math.max(from, knownTop), from - delta)
  }
  el.scrollTop = Math.max(0, from + delta)
  return el.scrollTop
}

export interface BaseOptions {
  dark: boolean
  wrap: boolean
  readOnly: boolean
  /** `null`: not highlighted. */
  language: Extension | null
}

// Made once: each call makes another style sheet, never removed from the roots it was used in.
const look = {
  '&': { height: '100%', backgroundColor: 'var(--bg)', color: 'var(--text)', fontSize: '12.5px' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '20px' },
  '.cm-content': { padding: '0', caretColor: 'var(--text)' },
  '.cm-line': { padding: '0' },
  '.cm-gutters': { backgroundColor: 'var(--bg)', color: 'var(--faint)', border: 'none' },
  '.cm-lineNumbers .cm-gutterElement': { padding: '0 16px 0 8px' },
  '.cm-marked': { backgroundColor: 'var(--accent-tint)' },
  '.cm-content ::selection, .cm-content::selection': { backgroundColor: 'var(--accent-tint)' },
}
const darkTheme = EditorView.theme(look, { dark: true })
const lightTheme = EditorView.theme(look, { dark: false })

const colors = syntaxHighlighting(
  HighlightStyle.define([
    {
      tag: [tags.keyword, tags.operatorKeyword, tags.modifier, tags.tagName],
      color: 'var(--hljs-keyword)',
    },
    { tag: [tags.string, tags.special(tags.string), tags.regexp], color: 'var(--hljs-string)' },
    { tag: [tags.number, tags.bool, tags.null, tags.atom], color: 'var(--hljs-number)' },
    { tag: [tags.comment, tags.meta], color: 'var(--hljs-comment)' },
    {
      tag: [
        tags.function(tags.variableName),
        tags.function(tags.propertyName),
        tags.definition(tags.function(tags.variableName)),
        tags.heading,
      ],
      color: 'var(--hljs-title)',
    },
    { tag: [tags.typeName, tags.className, tags.namespace], color: 'var(--hljs-type)' },
    { tag: [tags.propertyName, tags.attributeName, tags.link], color: 'var(--hljs-var)' },
  ]),
)

const parts = {
  dark: new Compartment(),
  wrap: new Compartment(),
  readOnly: new Compartment(),
  language: new Compartment(),
}

const partOf: { [K in keyof BaseOptions]: (value: BaseOptions[K]) => Extension } = {
  dark: (dark) => (dark ? darkTheme : lightTheme),
  wrap: (wrap) => (wrap ? EditorView.lineWrapping : []),
  readOnly: (readOnly) =>
    readOnly
      ? [
          EditorState.readOnly.of(true),
          EditorView.editable.of(false),
          // What cannot be typed in takes no focus by itself, and then no keys to scroll with.
          EditorView.contentAttributes.of({ tabindex: '0' }),
        ]
      : [],
  language: (language) => language ?? [],
}

/**
 * The look and the behavior every view of a file has. It has no undo history: an editor of an
 * `EditDoc` adds `editHistory`.
 */
export function editorBase(options: BaseOptions): Extension {
  return [
    parts.dark.of(partOf.dark(options.dark)),
    parts.wrap.of(partOf.wrap(options.wrap)),
    parts.readOnly.of(partOf.readOnly(options.readOnly)),
    parts.language.of(partOf.language(options.language)),
    EditorState.tabSize.of(4),
    lineNumbers(),
    colors,
  ]
}

/** Changes one option of a view made with `editorBase`, without making the view again. */
export function changeBase<K extends keyof BaseOptions>(
  option: K,
  value: BaseOptions[K],
): StateEffect<unknown> {
  return parts[option].reconfigure(partOf[option](value))
}

/**
 * Makes `extensions`, with `editorBase(options)` in them, the whole setup of a state that may have
 * had one before. A compartment keeps what it held through `StateEffect.reconfigure`, whatever is
 * in the new setup, so each is set as well: first, as CodeMirror would otherwise change the
 * compartments of the old state.
 */
export function replaceSetup(options: BaseOptions, extensions: Extension): StateEffect<unknown>[] {
  return [
    changeBase('dark', options.dark),
    changeBase('wrap', options.wrap),
    changeBase('readOnly', options.readOnly),
    changeBase('language', options.language),
    StateEffect.reconfigure.of(extensions),
  ]
}

/**
 * The language of a file named `name`, loaded when first asked for; `null` when it has none or
 * its code cannot be loaded: the file is then shown without colors.
 */
export async function languageOf(name: string): Promise<LanguageSupport | null> {
  try {
    return (await LanguageDescription.matchFilename(languages, name)?.load()) ?? null
  } catch {
    return null
  }
}

/** A line (from 0) at the top of what is seen, and how far into it that is, in px. */
export interface Place {
  line: number
  offset: number
}

/**
 * Where to scroll once `after` is shown in place of what had `top` at its top (PRD-37 decision
 * 45): the same line stays at the top, or the end shows when there is no such line any more. For
 * a change below what is seen this is not moving at all, so where the texts differ need not be
 * known.
 */
export function placeAfter(top: Place, after: Text): Place | 'end' {
  return top.line < after.lines ? top : 'end'
}

/** The place at the top of what `v` shows. */
export function topOf(v: EditorView): Place {
  // Scrolls first to where it was told to and could not yet, as a hidden page draws nothing.
  v.lineBlockAtHeight(0)
  const y = v.scrollDOM.scrollTop
  const block = v.lineBlockAtHeight(y)
  return { line: v.state.doc.lineAt(block.from).number - 1, offset: Math.max(0, y - block.top) }
}

/**
 * Scrolls `v` to `place`, and `left` to the right. Exact, and the way back from `topOf`, only in a
 * view with `scrollHandler`.
 */
export function toPlace(v: EditorView, place: Place | 'end', left = 0): StateEffect<unknown> {
  if (place === 'end') {
    return EditorView.scrollIntoView(v.state.doc.length, { y: 'end', yMargin: 0 })
  }
  return EditorView.scrollIntoView(v.state.doc.line(place.line + 1).from, {
    y: 'start',
    yMargin: -place.offset,
    x: 'start',
    xMargin: -left,
  })
}

/**
 * Scrolls to the top of a line. By itself CodeMirror goes by the letters of a line, which start
 * below its top: each way back to where one was would then scroll a little further.
 */
export const scrollHandler: Extension = EditorView.scrollHandler.of(
  (v, range, { x, y, xMargin, yMargin }) => {
    if (y !== 'start') return false
    v.scrollDOM.scrollTop = v.lineBlockAt(range.head).top - yMargin
    if (x === 'start') v.scrollDOM.scrollLeft = -xMargin
    return true
  },
)

/** `selection` of `before`, put at the same lines and columns of `after`, or as near as it has. */
export function selectionAfter(
  selection: EditorSelection,
  before: Text,
  after: Text,
): EditorSelection {
  const moved = (pos: number) => {
    const from = before.lineAt(pos)
    const to = after.line(Math.min(from.number, after.lines))
    return Math.min(to.from + (pos - from.from), to.to)
  }
  const { anchor, head } = selection.main
  return EditorSelection.single(moved(anchor), moved(head))
}

/**
 * What one step of indentation is in `text`: as its first indented line has it. The ` * ` lines of
 * a comment on top are not indented, only lined up.
 */
export function indentOf(text: Text): string {
  for (const line of text.iterLines()) {
    const indent = /^(?:\t| +)(?!\s*(?:\*|$))/.exec(line)
    if (indent) return indent[0]
  }
  return '  '
}

/** How much of the bottom of the window a phone's keyboard covers, in px. */
export function keyboardHeight(
  windowHeight: number,
  viewport: { offsetTop: number; height: number },
): number {
  return Math.max(0, windowHeight - (viewport.offsetTop + viewport.height))
}

/**
 * Tells `onCovered`, now and as it changes, how much of the bottom of the window a phone's keyboard
 * covers: it does not make the page smaller. When it comes up while the editor has the focus, the
 * cursor is scrolled to. Returns what ends it.
 */
export function followKeyboard(
  viewOf: () => EditorView | null,
  onCovered: (px: number) => void = () => {},
): () => void {
  const viewport = window.visualViewport
  if (!viewport) return () => {}
  let seenHeight = viewport.height
  function follow() {
    if (!viewport) return
    onCovered(keyboardHeight(window.innerHeight, viewport))
    const shrank = viewport.height < seenHeight
    seenHeight = viewport.height
    const view = viewOf()
    // Not while only reading: zooming in makes it smaller too.
    if (shrank && view?.hasFocus) {
      view.dispatch({ effects: EditorView.scrollIntoView(view.state.selection.main.head) })
    }
  }
  follow()
  viewport.addEventListener('resize', follow)
  viewport.addEventListener('scroll', follow)
  return () => {
    viewport.removeEventListener('resize', follow)
    viewport.removeEventListener('scroll', follow)
  }
}

/** Marks the line that starts at this position, and no other one; `null`: none. */
export const setMark = StateEffect.define<number | null>()

const markOnLine = Decoration.line({ class: 'cm-marked' })
const markOnNumber = new (class extends GutterMarker {
  override elementClass = 'cm-marked'
})()

/** Where the marked line starts. */
export const markedLine = StateField.define<number | null>({
  create: () => null,
  update(at, tr) {
    for (const e of tr.effects) if (e.is(setMark)) return e.value
    return at === null || !tr.docChanged ? at : tr.newDoc.lineAt(tr.changes.mapPos(at)).from
  },
  provide: (field) => [
    EditorView.decorations.from(field, (at) =>
      at === null ? Decoration.none : Decoration.set(markOnLine.range(at)),
    ),
    gutterLineClass.from(field, (at) =>
      at === null ? RangeSet.empty : RangeSet.of(markOnNumber.range(at)),
    ),
  ],
})
