<script lang="ts">
import type { EditDoc } from '../../files/edit/edits'

/** The files already looked at for being empty: it is asked once, when the text is first there. */
const asked = new WeakSet<EditDoc>()
</script>

<script setup lang="ts">
// The View and Edit buttons of a Markdown or html file, for the `mode` slot of EditFrame. A file
// opened empty has nothing to view, so it starts in Edit. That is written down as the user's own
// choice would be: going by the text every time would switch to View at the first letter typed.
import { computed, watch } from 'vue'
import type { MachineId } from '../../api'
import { viewerKindOf } from '../../files/viewers'
import { texts } from '../../texts'
import { type FileMode, fileModeOf, setFileMode } from '../../workspace/tabs'

const props = defineProps<{ machine: MachineId; path: string; line?: number; doc: EditDoc }>()

const MODES: { mode: FileMode; text: string }[] = [
  { mode: 'view', text: texts.modeView },
  { mode: 'edit', text: texts.modeEdit },
]
const hasModes = computed(() => ['markdown', 'html'].includes(viewerKindOf(props.path, 'text')))
const current = computed(() => fileModeOf(props.machine, props.path))

watch(
  () => props.doc.phase,
  (phase) => {
    const { doc } = props
    // Too big is not empty: one that others empty later stays as it is shown.
    if (phase !== 'too-big' && (phase !== 'ready' || doc.state === null)) return
    if (asked.has(doc)) return
    asked.add(doc)
    // A later `rev`: it had other content before anything showed it.
    if (!hasModes.value || phase !== 'ready' || doc.rev > 0 || doc.text() !== '') return
    setFileMode(props.machine, props.path, 'edit')
  },
  // Before anything is drawn: an html file viewed asks the core for a preview at once.
  { immediate: true, flush: 'sync' },
)
</script>

<template>
  <div v-if="hasModes" class="flex shrink-0 items-center gap-0.5">
    <button
      v-for="{ mode, text } in MODES"
      :key="mode"
      type="button"
      class="inline-flex h-6 items-center rounded-md px-1.5 text-[12px] transition-colors duration-100 hover:bg-sunken hover:text-fg"
      :class="current === mode ? 'bg-sunken text-fg' : 'text-muted'"
      :aria-pressed="current === mode"
      :data-test="`mode-${mode}`"
      @click="setFileMode(machine, path, mode)"
    >
      {{ text }}
    </button>
  </div>
</template>
