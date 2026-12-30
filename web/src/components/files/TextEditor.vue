<script setup lang="ts">
// Setting its `state` in here after a save would end a composition of the input method.
import { defaultKeymap, historyKeymap, indentWithTab, undo } from '@codemirror/commands'
import { indentUnit } from '@codemirror/language'
import type { EditorState, Extension } from '@codemirror/state'
import { EditorView, keymap } from '@codemirror/view'
import {
  computed,
  inject,
  onBeforeUnmount,
  onMounted,
  ref,
  useTemplateRef,
  watch,
} from 'vue'
import type { MachineId } from '../../api'
import {
  type BaseOptions,
  changeBase,
  editorBase,
  followKeyboard,
  indentOf,
  languageOf,
  markedLine,
  mountInShadow,
  onBarsShiftKey,
  type Place,
  placeAfter,
  replaceSetup,
  scrollHandler,
  selectionAfter,
  setMark,
  shiftScroll,
  topOf,
  toPlace,
} from '../../files/edit/editor'
import { editHistory, openEdit } from '../../files/edit/edits'
import { fileTabEntry } from '../../files/fileTabs'
import { baseName } from '../../files/path'
import { useWrap } from '../../files/textPrefs'
import { useTheme } from '../../theme'

const props = defineProps<{ machine: MachineId; path: string; line?: number }>()

const doc = openEdit(props.machine, props.path)
const entry = fileTabEntry(props.machine, props.path)
const prefs = useWrap()
const theme = useTheme()
const dark = computed(() => theme.value === 'monokai')
const readOnly = computed(() => doc.readonly !== null)

const ABOVE_PX = 60

const hostEl = useTemplateRef<HTMLDivElement>('host')
let view: EditorView | null = null
let language: Extension | null = null

function extensions(state: EditorState, base: BaseOptions): Extension {
  return [
    editHistory,
    keymap.of([indentWithTab, ...defaultKeymap, ...historyKeymap]),
    editorBase(base),
    indentUnit.of(indentOf(state.doc)),
    EditorView.contentAttributes.of(() => ({ 'aria-label': baseName(props.machine, props.path) })),
    markedLine,
    scrollHandler,
  ]
}

defineExpose({
  focus: () => view?.focus(),
  undo: () => {
    if (view) undo(view)
  },
})

function configured(state: EditorState): EditorState {
  const base = { dark: dark.value, wrap: prefs.wrap, readOnly: readOnly.value, language }
  return state.update({
    effects: [...replaceSetup(base, extensions(state, base)), setMark.of(null)],
  }).state
}

function goToLine(v: EditorView, n: number) {
  entry.lineShown = n
  const { doc: text } = v.state
  if (n > text.lines) {
    v.dispatch({ effects: [toPlace(v, 'end'), setMark.of(null)] })
    return
  }
  const { from } = text.line(n)
  v.dispatch({
    effects: [
      EditorView.scrollIntoView(from, { y: 'start', yMargin: ABOVE_PX }),
      setMark.of(from),
    ],
  })
}

// Not read as the width changes: the browser may have scrolled by itself by then.
let width = 0
let place: Place | null = null
let placeFrame: number | null = null

function notePlace() {
  placeFrame ??= requestAnimationFrame(() => {
    placeFrame = null
    if (view && prefs.wrap && view.scrollDOM.offsetWidth === width) place = topOf(view)
  })
}

const resizer = new ResizeObserver(() => {
  if (!view) return
  const before = width
  width = view.scrollDOM.offsetWidth
  if (before === 0 || width === before || !prefs.wrap || !place) return
  view.dispatch({ effects: toPlace(view, placeAfter(place, view.state.doc)) })
})

let knownTop = 0
const stopBarsShift = inject(onBarsShiftKey, null)?.((delta) => {
  if (view) knownTop = shiftScroll(view.scrollDOM, delta, knownTop)
})

/** How much of the bottom of the page a phone's keyboard covers. */
const covered = ref(0)
const stopKeyboard = followKeyboard(
  () => view,
  (px) => (covered.value = px),
)

onMounted(() => {
  if (doc.state === null) return
  const root = mountInShadow(hostEl.value!)
  view = new EditorView({
    state: configured(doc.state),
    root,
    parent: root,
    dispatchTransactions(trs, v) {
      for (const tr of trs) doc.update(tr.state, tr.changes)
      v.update(trs)
      if (trs.some((tr) => tr.docChanged)) notePlace()
    },
  })
  const { scrollDOM } = view
  width = scrollDOM.offsetWidth
  resizer.observe(scrollDOM)
  scrollDOM.addEventListener(
    'scroll',
    () => {
      knownTop = scrollDOM.scrollTop
      notePlace()
    },
    { passive: true },
  )
  const { line } = props
  const { scroll } = entry
  if (line !== undefined && (entry.lineShown !== line || scroll === null)) goToLine(view, line)
  else if (scroll) view.dispatch({ effects: toPlace(view, placeAfter(scroll, view.state.doc)) })
})

onBeforeUnmount(() => {
  stopBarsShift?.()
  resizer.disconnect()
  if (placeFrame !== null) cancelAnimationFrame(placeFrame)
  stopKeyboard()
  if (!view) return
  entry.scroll = topOf(view)
  void doc.flush()
  view.destroy()
  view = null
})

watch(
  () => doc.rev,
  () => {
    if (!view || doc.state === null) return
    const { state: before } = view
    const top = topOf(view)
    const left = view.scrollDOM.scrollLeft
    const marked = before.field(markedLine)
    const markedNo = marked === null ? Infinity : before.doc.lineAt(marked).number
    const next = configured(doc.state)
    const text = next.doc
    view.setState(
      next.update({ selection: selectionAfter(before.selection, before.doc, text) }).state,
    )
    view.dispatch({
      effects: [
        toPlace(view, placeAfter(top, text), left),
        setMark.of(markedNo > text.lines ? null : text.line(markedNo).from),
      ],
    })
  },
)
watch(
  () => props.line,
  (n) => {
    if (view && n !== undefined) goToLine(view, n)
  },
)
watch(dark, (on) => view?.dispatch({ effects: changeBase('dark', on) }))
watch(readOnly, (on) => view?.dispatch({ effects: changeBase('readOnly', on) }))
watch(
  () => prefs.wrap,
  (on) => {
    view?.dispatch({ effects: changeBase('wrap', on) })
    notePlace()
  },
)
watch(
  () => props.path,
  async (path) => {
    const found = await languageOf(baseName(props.machine, path))
    if (props.path !== path || found === language) return
    language = found
    view?.dispatch({ effects: changeBase('language', found) })
  },
  { immediate: true },
)
</script>

<template>
  <div
    ref="host"
    class="flex min-h-0 min-w-0 flex-1 flex-col"
    :style="{ paddingBottom: `${covered}px` }"
    data-test="text-editor"
  />
</template>
