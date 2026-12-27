<script setup lang="ts">
// Editing a system prompt (PRD-65): CodeMirror looking like a plain text field, as the text is long
// and mostly prose: no line numbers, no colors, the page's own font. One view for all the agents, each
// with its own state, so that undoing never brings back another one's text.
//
// `text` has the last word on what is shown. What is typed here comes back as `text` and changes
// nothing; anything else in it was written elsewhere, and is put in as one change that can be undone.
import { defaultKeymap, history, historyKeymap, isolateHistory } from '@codemirror/commands'
import { Annotation, EditorState, Text } from '@codemirror/state'
import { EditorView, keymap, placeholder } from '@codemirror/view'
import { nextTick, onBeforeUnmount, onMounted, useTemplateRef, watch } from 'vue'
import { spanOf } from '../../files/edit/changes'
import {
  followKeyboard,
  mountInShadow,
  placeAfter,
  scrollHandler,
  topOf,
  toPlace,
} from '../../files/edit/editor'
import { offsetIn, type Spot } from '../../promptPlace'
import { touchPrimary } from '../../touch'

const props = defineProps<{
  /** Whose prompt it is. */
  id: string
  text: string
  label: string
  /** Said in place of no text. */
  empty: string
  /** Where it was left, kept up to date. */
  spot: Spot
  /** Whether it is shown. */
  active: boolean
}>()
const emit = defineEmits<{ edit: [text: string] }>()

const hostEl = useTemplateRef<HTMLElement>('host')
let view: EditorView | null = null
/** Of the agents not shown. */
const states = new Map<string, EditorState>()

const look = EditorView.theme({
  '&': { height: '100%', color: 'var(--text)' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': {
    fontFamily: 'var(--font-sans)',
    lineHeight: 'inherit',
    overscrollBehavior: 'contain',
    scrollbarWidth: 'thin',
  },
  '.cm-content': { padding: '12px 0', caretColor: 'var(--text)' },
  '.cm-line': { padding: '0 14px' },
  '.cm-placeholder': { color: 'var(--muted)' },
  '.cm-content ::selection, .cm-content::selection': { backgroundColor: 'var(--accent-tint)' },
})

/** On a change that comes from `text`. */
const fromOutside = Annotation.define<true>()

const linesOf = (text: string) => Text.of(text.split('\n'))

function stateFor(text: string): EditorState {
  return EditorState.create({
    doc: linesOf(text),
    extensions: [
      history(),
      // Not its Escape, which takes back a selection: here it is the dialog's.
      keymap.of([...defaultKeymap.filter(({ key }) => key !== 'Escape'), ...historyKeymap]),
      look,
      EditorView.lineWrapping,
      EditorState.tabSize.of(4),
      EditorView.contentAttributes.of(() => ({ 'aria-label': props.label })),
      placeholder(props.empty),
      scrollHandler,
      EditorView.updateListener.of(({ docChanged, state, transactions }) => {
        if (docChanged && !transactions.some((tr) => tr.annotation(fromOutside))) {
          emit('edit', state.doc.toString())
        }
      }),
    ],
  })
}

// --- Its place ---

let spot = props.spot
/** Where `restore` scrolled to; `null` once the user went on from there. */
let restored: number | null = null

function note() {
  if (!view) return
  const { scrollTop } = view.scrollDOM
  // As in PromptReader: a place kept as it is does not move by going back and forth.
  if (restored !== null && Math.abs(scrollTop - restored) <= 1) return
  restored = null
  spot.place = scrollTop <= 0 ? null : topOf(view)
}

function restore() {
  if (!view) return
  const { line, offset } = spot.place ?? { line: 0, offset: 0 }
  const place = placeAfter({ line, offset: 0 }, view.state.doc)
  view.dispatch({ effects: toPlace(view, place) })
  // Measures at once what was just scrolled to: only then is its height known.
  view.lineBlockAtHeight(0)
  if (place !== 'end' && offset > 0) {
    const { height } = view.lineBlockAt(view.state.doc.line(line + 1).from)
    view.dispatch({ effects: toPlace(view, { line, offset: offsetIn(offset, height) }) })
    view.lineBlockAtHeight(0)
  }
  restored = view.scrollDOM.scrollTop
}

/** With the scrollbar, and 0 while hidden. */
let width = 0
const resizer = new ResizeObserver(() => {
  const before = width
  width = view?.scrollDOM.offsetWidth ?? 0
  if (before !== 0 && width !== 0 && width !== before) restore()
})

let frame: number | null = null
function onScroll() {
  frame ??= requestAnimationFrame(() => {
    frame = null
    if (props.active && view?.scrollDOM.offsetWidth === width) note()
  })
}

const stopKeyboard = followKeyboard(() => view)

// --- What it shows ---

function show(text: string) {
  if (!view) return
  const before = view.state.doc
  const after = linesOf(text)
  if (before.eq(after)) return
  view.dispatch({
    changes: spanOf(before, after),
    annotations: [fromOutside.of(true), isolateHistory.of('full')],
  })
}

onMounted(() => {
  const root = mountInShadow(hostEl.value!)
  view = new EditorView({ state: stateFor(props.text), root, parent: root })
  width = view.scrollDOM.offsetWidth
  resizer.observe(view.scrollDOM)
  view.scrollDOM.addEventListener('scroll', onScroll, { passive: true })
  if (props.active) restore()
})
onBeforeUnmount(() => {
  stopKeyboard()
  resizer.disconnect()
  if (frame !== null) cancelAnimationFrame(frame)
  if (props.active) note()
  view?.destroy()
  view = null
})

// Before anything is drawn, so that what is on screen is still what the place is read from.
watch(
  () => [props.id, props.text, props.active] as const,
  async ([id, text, active], [oldId, , wasActive]) => {
    if (!view) return
    if (id === oldId && active === wasActive && view.state.doc.eq(linesOf(text))) return
    if (wasActive) note()
    spot = props.spot
    if (id !== oldId) {
      states.set(oldId, view.state)
      view.setState(states.get(id) ?? stateFor(text))
    }
    show(text)
    if (!active) return
    if (id !== oldId || !wasActive) await nextTick()
    restore()
  },
)

defineExpose({ focus: () => view?.focus() })

// iOS zooms in on a field with smaller letters, on its side too, where the page is wide.
const size = touchPrimary() ? '' : 'md:text-[15px]'
</script>

<template>
  <div
    ref="host"
    class="min-h-0 flex-1 overflow-hidden rounded-lg border border-line bg-sunken text-[16px] leading-[1.65] focus-within:outline-2 focus-within:-outline-offset-1 focus-within:outline-accent md:leading-[1.7]"
    :class="size"
    data-test="prompt-editor"
  />
</template>
