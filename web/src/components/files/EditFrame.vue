<script setup lang="ts">
// The frame of a text file's tab (PRD-40): on top what is to be told about the file and its
// controls, below them the editor, or what else the file can only be shown with.
//
// Slots, each given the file's `doc`: `bars` for the notices, `mode` for the View and Edit
// buttons, and the default one for what is shown in place of the editor. A slot given counts as
// filled: leave it out (`v-if` on its template) for the frame's own.
import { computed, nextTick, onBeforeUnmount, onMounted, provide, useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { focusEditorKey } from '../../files/edit/editor'
import { type EditDoc, openEdit } from '../../files/edit/edits'
import { fileTabEntry } from '../../files/fileTabs'
import { encodingLabel } from '../../files/textDoc'
import { setWrap, useWrap } from '../../files/textPrefs'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import EncodingMenu from './EncodingMenu.vue'
import TextEditor from './TextEditor.vue'
import TextViewer from './TextViewer.vue'

const props = defineProps<{ machine: MachineId; path: string; line?: number }>()
defineSlots<{
  bars?(props: { doc: EditDoc }): unknown
  mode?(props: { doc: EditDoc }): unknown
  default?(props: { doc: EditDoc }): unknown
}>()

const doc = openEdit(props.machine, props.path)
const entry = fileTabEntry(props.machine, props.path)
const prefs = useWrap()

/**
 * `none`: there is no text to show. `viewer`: too big, or on a Hub that cannot edit; the text is
 * then read piece by piece by the viewer, which has its own encoding and wrapping.
 */
const content = computed<'none' | 'viewer' | 'editor'>(() => {
  if (doc.phase === 'too-big') return 'viewer'
  if (doc.phase !== 'ready') return 'none'
  return doc.state === null ? 'viewer' : 'editor'
})

const STATUS = {
  saving: texts.editSaving,
  saved: texts.editSaved,
  'not-saved': texts.editNotSaved,
}

/** Why the file cannot be edited. */
const note = computed(() => {
  if (doc.phase === 'too-big') return texts.editTooBig
  switch (doc.readonly) {
    case null:
      return null
    case 'hub':
      return texts.lockHub
    case 'trash':
      return texts.lockTrash
    case 'denied':
      return texts.editDenied
    case 'unreadable':
      return texts.editUnreadable(encodingLabel(doc.encoding))
    case 'outdated': {
      const m = machineOf(props.machine)
      const name = props.machine === 'local' ? texts.localMachine : (m?.name ?? props.machine)
      return texts.editOutdated(name, m?.remoteVersion ?? texts.versionUnknown)
    }
  }
})

const editorRef = useTemplateRef('editor')
const encodingRef = useTemplateRef('encoding')

provide(focusEditorKey, () => void nextTick(() => editorRef.value?.focus()))

// On the window: a file just opened leaves the focus outside the editor.
function onKeydown(e: KeyboardEvent) {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== 's') return
  e.preventDefault()
  void doc.flush()
}
onMounted(() => window.addEventListener('keydown', onKeydown))
onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col" data-test="edit-frame">
    <div class="shrink-0">
      <slot name="bars" :doc="doc" />
      <p
        v-if="note !== null && content !== 'none' && !$slots.default"
        role="status"
        class="border-b border-line bg-sunken px-4 py-1.5 text-center text-[13px] text-muted"
        data-test="edit-note"
      >
        {{ note }}
        <button
          v-if="doc.readonly === 'unreadable'"
          type="button"
          class="ml-2 rounded-md border border-line px-2 py-0.5 text-fg hover:bg-surface-hover"
          data-test="edit-note-encoding"
          @click="encodingRef?.show()"
        >
          {{ texts.reopenWithEncoding }}
        </button>
      </p>
      <div
        v-if="content === 'editor' || $slots.mode"
        class="flex h-8 items-center gap-1.5 border-b border-line px-2"
        data-test="edit-toolbar"
      >
        <slot name="mode" :doc="doc" />
        <template v-if="content === 'editor'">
          <span class="mr-auto min-w-0 truncate px-1.5 text-[12px] text-muted" data-test="edit-status">{{
            doc.status === null ? '' : STATUS[doc.status]
          }}</span>
          <EncodingMenu
            ref="encoding"
            :encoding="doc.encoding"
            :blocked="doc.stuck ? texts.editSettleFirst : undefined"
            @pick="doc.reopenWith($event)"
          />
          <button
            v-if="!$slots.default"
            type="button"
            class="inline-flex h-6 shrink-0 items-center rounded-md px-1.5 text-[12px] transition-colors duration-100 hover:bg-sunken hover:text-fg"
            :class="prefs.wrap ? 'bg-sunken text-fg' : 'text-muted'"
            :aria-pressed="prefs.wrap"
            data-test="wrap-lines"
            @click="setWrap(!prefs.wrap)"
          >
            {{ texts.wrapLines }}
          </button>
        </template>
      </div>
    </div>
    <div
      v-if="content === 'none'"
      class="min-h-0 flex-1 overflow-y-auto p-6 text-[13.5px] text-muted"
    >
      <p v-if="doc.phase === 'loading'" data-test="edit-loading">{{ texts.loading }}</p>
      <template v-else>
        <p data-test="edit-error">{{ texts.fileUnreadable }}</p>
        <Btn class="mt-4" data-test="edit-retry" @click="doc.retry()">{{ texts.retry }}</Btn>
      </template>
    </div>
    <slot v-else-if="$slots.default" :doc="doc" />
    <TextEditor
      v-else-if="content === 'editor'"
      ref="editor"
      :machine="machine"
      :path="path"
      :line="line"
    />
    <TextViewer
      v-else
      :machine="machine"
      :path="path"
      :line="line"
      :version="entry.version"
    />
  </section>
</template>
