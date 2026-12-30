// The Hub's CSP blocks the `<style>` CodeMirror puts into a page. In a shadow root it uses
// `adoptedStyleSheets`, which the CSP allows: every `EditorView` needs `root: mountInShadow(host)`.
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

/** A host can only ever have one shadow root. */
export function mountInShadow(host: HTMLElement): ShadowRoot {
  return host.shadowRoot ?? host.attachShadow({ mode: 'open' })
}

export const focusEditorKey: InjectionKey<() => void> = Symbol('focusEditor')

export const onBarsShiftKey: InjectionKey<(fn: (delta: number) => void) => () => void> =
  Symbol('onBarsShift')

export function shiftScroll(el: HTMLElement, delta: number, knownTop: number): number {
  let from = el.scrollTop
  // With more room at the end of the text the browser has scrolled back by itself already, and
  // its event for that is still to come.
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

export function changeBase<K extends keyof BaseOptions>(
  option: K,
  value: BaseOptions[K],
): StateEffect<unknown> {
  return parts[option].reconfigure(partOf[option](value))
}

/**
 * A compartment keeps what it held through `StateEffect.reconfigure`, so each is set as well:
 * first, as CodeMirror would otherwise change the compartments of the old state.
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

export async function languageOf(name: string): Promise<LanguageSupport | null> {
  try {
    return (await LanguageDescription.matchFilename(languages, name)?.load()) ?? null
  } catch {
    return null
  }
}

export interface Place {
  line: number
  offset: number
}

export function placeAfter(top: Place, after: Text): Place | 'end' {
  return top.line < after.lines ? top : 'end'
}

export function topOf(v: EditorView): Place {
  // Scrolls first to where it was told to and could not yet: a hidden page draws nothing.
  v.lineBlockAtHeight(0)
  const y = v.scrollDOM.scrollTop
  const block = v.lineBlockAtHeight(y)
  return { line: v.state.doc.lineAt(block.from).number - 1, offset: Math.max(0, y - block.top) }
}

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

/** By itself CodeMirror scrolls to the letters of a line, which start below its top. */
export const scrollHandler: Extension = EditorView.scrollHandler.of(
  (v, range, { x, y, xMargin, yMargin }) => {
    if (y !== 'start') return false
    v.scrollDOM.scrollTop = v.lineBlockAt(range.head).top - yMargin
    if (x === 'start') v.scrollDOM.scrollLeft = -xMargin
    return true
  },
)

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

export function indentOf(text: Text): string {
  for (const line of text.iterLines()) {
    const indent = /^(?:\t| +)(?!\s*(?:\*|$))/.exec(line)
    if (indent) return indent[0]
  }
  return '  '
}

export function keyboardHeight(
  windowHeight: number,
  viewport: { offsetTop: number; height: number },
): number {
  return Math.max(0, windowHeight - (viewport.offsetTop + viewport.height))
}

/** A phone's keyboard covers the bottom of the window without making the page smaller. */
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
    // Zooming in makes the visual viewport smaller too.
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

export const setMark = StateEffect.define<number | null>()

const markOnLine = Decoration.line({ class: 'cm-marked' })
const markOnNumber = new (class extends GutterMarker {
  override elementClass = 'cm-marked'
})()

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
