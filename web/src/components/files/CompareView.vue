<script lang="ts">
import { EditorView } from '@codemirror/view'

// Made once: each call makes another style sheet, never removed from the roots it was used in.
const underline = (color: string) => ({
  background: `linear-gradient(${color}, ${color}) bottom/100% 2px no-repeat`,
})
const sides = EditorView.theme({
  '&.cm-merge-a .cm-changedLine, .cm-deletedChunk': { backgroundColor: 'var(--del)' },
  '&.cm-merge-b .cm-changedLine': { backgroundColor: 'var(--add)' },
  '&.cm-merge-a .cm-changedText, & .cm-deletedChunk .cm-deletedText': underline('var(--del-ink)'),
  '&.cm-merge-b .cm-changedText': underline('var(--add-ink)'),
  '&.cm-merge-a .cm-changedLineGutter, & .cm-deletedLineGutter': { background: 'var(--del-ink)' },
  '&.cm-merge-b .cm-changedLineGutter': { background: 'var(--add-ink)' },
  '.cm-deletedChunk': { paddingLeft: '0' },
  '.cm-mergeView &.cm-merge-b': { borderLeft: '1px solid var(--line)' },
})
</script>

<script setup lang="ts">
// What was typed beside what the disk has (PRD-40 decision 30), in the middle of the frame of a
// file others changed: side by side, or on a narrow screen in one column, where a line both have
// is there once and a difference is mine above theirs. Its buttons are those of the bar.
import { MergeView, unifiedMergeView } from '@codemirror/merge'
import { EditorState, type Extension, type Text } from '@codemirror/state'
import {
  computed,
  onBeforeUnmount,
  onMounted,
  ref,
  shallowRef,
  useTemplateRef,
  watch,
} from 'vue'
import type { MachineId } from '../../api'
import { setSeen } from '../../files/edit/compare'
import { changeBase, editorBase, languageOf, mountInShadow } from '../../files/edit/editor'
import type { EditDoc } from '../../files/edit/edits'
import { textOf } from '../../files/edit/entry'
import { baseName } from '../../files/path'
import { useWrap } from '../../files/textPrefs'
import { texts } from '../../texts'
import { useTheme } from '../../theme'

const props = defineProps<{ machine: MachineId; path: string; doc: EditDoc }>()

const prefs = useWrap()
const theme = useTheme()
const dark = computed(() => theme.value === 'monokai')

const hostEl = useTemplateRef<HTMLDivElement>('host')
/** What the disk has, and the language both are colored in. */
const shown = shallowRef<{ theirs: Text; language: Extension | null } | null>(null)

const screen = window.matchMedia('(min-width: 761px)')
const wide = ref(screen.matches)
const followScreen = () => (wide.value = screen.matches)
screen.addEventListener('change', followScreen)

interface Drawn {
  views: EditorView[]
  destroy: () => void
}
let drawn: Drawn | null = null

/** Goes up when the answer to a read is of no use any more. */
let reading = 0

async function read() {
  const seq = ++reading
  const [theirs, language] = await Promise.all([
    props.doc.theirs(),
    // Before anything is drawn: lines only I have are colored once, when they are made.
    languageOf(baseName(props.machine, props.path)),
  ])
  if (seq !== reading) return
  setSeen(props.doc, theirs.hash)
  shown.value = { theirs: textOf(theirs.text), language }
}

function draw() {
  drawn?.destroy()
  drawn = null
  const mine = props.doc.state?.doc
  if (!shown.value || !mine) return
  const { theirs, language } = shown.value
  const root = mountInShadow(hostEl.value!)
  const setup = (label: string): Extension => [
    editorBase({ dark: dark.value, wrap: prefs.wrap, readOnly: true, language }),
    sides,
    EditorView.contentAttributes.of({ 'aria-label': label }),
    // What it writes in place of the middle of very many lines only I have.
    EditorState.phrases.of({ '$ more lines': texts.editMoreLines('$') }),
  ]
  if (wide.value) {
    const merge = new MergeView({
      a: { doc: mine, extensions: setup(texts.editMine) },
      b: { doc: theirs, extensions: setup(texts.editOnDisk) },
      root,
      parent: root,
    })
    drawn = { views: [merge.a, merge.b], destroy: () => merge.destroy() }
  } else {
    // It puts the lines of `original` above those of the document.
    const view = new EditorView({
      doc: theirs,
      extensions: [
        setup(baseName(props.machine, props.path)),
        unifiedMergeView({ original: mine, mergeControls: false }),
      ],
      root,
      parent: root,
    })
    drawn = { views: [view], destroy: () => view.destroy() }
  }
}

watch([shown, wide], draw, { flush: 'post' })
watch(dark, (on) => {
  for (const v of drawn?.views ?? []) v.dispatch({ effects: changeBase('dark', on) })
})
watch(
  () => prefs.wrap,
  (on) => {
    for (const v of drawn?.views ?? []) v.dispatch({ effects: changeBase('wrap', on) })
  },
)

onMounted(() => void read())
onBeforeUnmount(() => {
  reading++
  screen.removeEventListener('change', followScreen)
  setSeen(props.doc, null)
  drawn?.destroy()
  drawn = null
})
</script>

<template>
  <div class="flex min-h-0 min-w-0 flex-1 flex-col" data-test="compare-view">
    <p v-if="shown === null" class="p-6 text-[13.5px] text-muted" data-test="compare-loading">
      {{ texts.loading }}
    </p>
    <template v-else>
      <div class="flex shrink-0 border-b border-line text-[12px] font-medium" data-test="compare-sides">
        <span class="bg-del px-3 py-1 text-del-ink md:flex-1">{{ texts.editMine }}</span>
        <span class="bg-add px-3 py-1 text-add-ink md:flex-1">{{ texts.editOnDisk }}</span>
      </div>
      <div ref="host" class="flex min-h-0 min-w-0 flex-1 flex-col" data-test="compare-host" />
    </template>
  </div>
</template>
