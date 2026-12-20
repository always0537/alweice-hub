<script setup lang="ts">
// One tool call as V1 shows it: a line with the kind's icon, its verb and the target, and on the
// right whether it is running or failed and, for a file edit, the lines added and removed. When
// it has content the line opens it: a file edit's diff, otherwise the output, or with neither
// the input; a failed call shows its output (the error), never a diff, and starts open. A tool
// without a kind (an older item) shows only its title and does not open. A to-do call whose
// change the conversation knows (`todoStateKey`) shows what it changed instead of the verb and
// target. Everything inside is shown as text, never as HTML. In a conversation, a call that reads
// or writes one file that exists on its machine has an Open file button beside the line (not
// inside: a click on it must not open the card).
import { computed, inject, ref, watch } from 'vue'
import type { ToolItem } from '../../api'
import { useOpenButtons } from '../../files/openButtons'
import { toolFilePath } from '../../files/pathLinks'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import CopyBtn from '../ui/CopyBtn.vue'
import Icon from '../ui/Icon.vue'
import DiffView from './DiffView.vue'
import { todoChangeText, todoState, todoStateKey } from './todos'
import { codePre, diffRows, stripAnsi, toolIcon, toolVerb } from './tools'

const props = defineProps<{
  tool: ToolItem
  /** Whether the conversation runs: only then is a call without a result running. */
  live: boolean
  /** Its position in the conversation's items; without it the card has no to-do change. */
  index?: number
}>()

const kind = computed(() => props.tool.kind ?? null)
const target = computed(() => props.tool.target ?? null)
const verb = computed(() => toolVerb(kind.value))
const icon = computed(() => toolIcon(kind.value))

const todos = inject(
  todoStateKey,
  computed(() => todoState([])),
)
/** What a to-do call changed, in words; `null` for any other call and one with no change known. */
const change = computed(() => {
  if (kind.value !== 'todos' || props.index === undefined) return null
  const found = todos.value.changes.get(props.index)
  return found ? todoChangeText(found) : null
})

const state = computed(() =>
  props.tool.ok === false ? 'failed' : props.tool.ok === null && props.live ? 'running' : 'done',
)

const text = (s: string | null | undefined) => (s ? stripAnsi(s) : '')
const output = computed(() => text(props.tool.output))
const input = computed(() => text(props.tool.input))
// A failed edit did not happen: its output tells why.
const diff = computed(() => (props.tool.ok === false ? null : (props.tool.diff ?? null)))
const rows = computed(() => (diff.value ? diffRows(diff.value) : []))
const added = computed(() => rows.value.filter((r) => r.kind === 'add').length)
const removed = computed(() => rows.value.filter((r) => r.kind === 'del').length)

/** What opening the card shows; `null` when there is nothing to open. */
const body = computed<{ diff: true } | { text: string } | null>(() => {
  if (kind.value === null) return null
  if (diff.value) return { diff: true }
  const shown = output.value || input.value
  return shown ? { text: shown } : null
})

const open = ref(false)
// A failed call starts open, also when it fails while on screen.
watch(
  state,
  (now) => {
    if (now === 'failed') open.value = true
  },
  { immediate: true },
)

function toggle() {
  if (body.value) open.value = !open.value
}

const card = ref<HTMLElement | null>(null)
const file = computed(() => toolFilePath(props.tool))
// A write is checked as soon as the card shows, before the file exists: its result asks again.
const buttons = useOpenButtons(
  () => [file.value],
  () => (card.value ? [card.value] : []),
  () => props.tool.ok,
)

</script>

<template>
  <div ref="card" :data-state="state" data-test="tool">
    <div class="group/tool flex items-center">
      <button
        type="button"
        class="flex min-h-[26px] min-w-0 flex-1 items-center gap-2 rounded-md text-left text-[14px] focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
        :class="body ? 'cursor-pointer' : 'cursor-default'"
        :aria-expanded="body ? open : undefined"
        @click="toggle"
      >
        <Icon
          :name="icon"
          :size="15"
          :class="state === 'failed' ? 'text-error' : 'text-faint'"
          :data-icon="icon"
        />
        <span class="flex min-w-0 items-center gap-2" data-test="tool-title">
          <span
            v-if="change !== null"
            class="min-w-0 truncate text-faint transition-colors duration-100 group-hover/tool:text-fg"
            :data-tip="change"
            data-test="todo-change"
            data-find
            >{{ change }}</span
          >
          <template v-else-if="verb !== null">
            <span class="shrink-0 text-faint transition-colors duration-100 group-hover/tool:text-fg">{{ verb }}</span>{{ ' ' }}<span v-if="target" class="min-w-0 truncate font-mono text-[13px] text-fg-2" :data-tip="target" data-test="tool-target" data-find>{{ target }}</span>
          </template>
          <span v-else class="min-w-0 truncate text-fg-2" :data-tip="tool.title" data-find>{{ tool.title }}</span>
        </span>
        <span class="ml-auto flex shrink-0 items-center gap-1.5 pl-2 font-mono text-xs">
          <span
            v-if="added || removed"
            class="flex items-center gap-1.5"
            role="img"
            :aria-label="texts.diffStat(added, removed)"
            data-test="tool-diffstat"
          >
            <span v-if="added" class="text-add-ink">+{{ added }}</span>
            <span v-if="removed" class="text-del-ink">−{{ removed }}</span>
          </span>
          <span
            v-if="state === 'running'"
            class="mark mark-working"
            role="img"
            :aria-label="texts.toolRunning"
          />
          <span
            v-else-if="state === 'failed'"
            class="font-sans font-medium text-error"
            data-test="tool-status"
            >{{ texts.toolFailed }}</span
          >
          <Icon
            v-if="body"
            name="chevron"
            :size="13"
            class="text-faint transition-transform duration-150 motion-reduce:transition-none"
            :class="open ? 'rotate-90' : ''"
          />
        </span>
      </button>
      <button
        v-if="buttons.openable(file)"
        type="button"
        class="ml-1 flex size-6 shrink-0 cursor-pointer items-center justify-center rounded text-faint transition-opacity duration-100 hover:bg-sunken hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none motion-reduce:transition-none"
        :class="[
          buttons.exists(file) ? '' : 'invisible',
          touchPrimary()
            ? ''
            : 'opacity-0 group-focus-within/tool:opacity-100 group-hover/tool:opacity-100',
        ]"
        :aria-label="texts.openFile"
        :data-tip="texts.openFile"
        data-test="tool-open"
        @click="buttons.open(file)"
      >
        <Icon name="file" :size="13" />
      </button>
    </div>

    <div
      v-if="open && body"
      class="relative mt-1 mb-1.5 ml-6 overflow-hidden rounded-lg border border-line bg-code"
      data-test="tool-body"
    >
      <div class="absolute top-1 right-1 z-[1]">
        <CopyBtn v-if="diff" :text="diff.newText" :label="texts.copyEditedCode" />
        <CopyBtn v-else-if="'text' in body" :text="body.text" :label="texts.copyToolOutput" />
      </div>
      <DiffView v-if="diff && 'diff' in body" :diff="diff" />
      <pre v-else-if="'text' in body" :class="[codePre, 'px-3 py-2 text-fg-2']">{{ body.text }}</pre>
      <p
        v-if="tool.truncated"
        class="border-t border-line px-3 py-1.5 text-[12px] text-faint"
        data-test="tool-truncated"
      >
        {{ texts.outputTruncated }}
      </p>
    </div>
  </div>
</template>
