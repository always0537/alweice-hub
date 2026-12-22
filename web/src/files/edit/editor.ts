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
import { Compartment, EditorState, type Extension, type StateEffect } from '@codemirror/state'
import { EditorView, lineNumbers } from '@codemirror/view'
import { tags } from '@lezer/highlight'

/** The shadow root of `host`; a host can only ever have one, so the one there is used again. */
export function mountInShadow(host: HTMLElement): ShadowRoot {
  return host.shadowRoot ?? host.attachShadow({ mode: 'open' })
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
