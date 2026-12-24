<script setup lang="ts">
// The earlier conversations `/resume` offers (PRD-48), over the field to write in as `SlashMenu`
// is: it takes no room from the conversation, the focus stays in the field, and `Composer` holds
// which one is selected and handles the keys. It is never taller than the room its part has above
// the field, as what sticks out of the main area is cut off and could not be scrolled to.
import { nextTick, onBeforeUnmount, onMounted, onUpdated, ref, useTemplateRef, watch } from 'vue'
import type { EarlierRow, EarlierStatus } from '../../earlier'
import { texts } from '../../texts'

const props = defineProps<{
  rows: EarlierRow[]
  /** Said instead of the rows; `null` when there are some. */
  status: EarlierStatus | null
  /** The index of the selected one. */
  active: number
  /** One is being opened: none can be picked. */
  busy: boolean
  listId: string
  optionId: (index: number) => string
}>()
const emit = defineEmits<{ pick: [row: EarlierRow] }>()

const root = useTemplateRef<HTMLElement>('root')

const MAX_HEIGHT = 320
// One row, in a part too low for more.
const MIN_HEIGHT = 56
const GAP = 8
const maxHeight = ref(MAX_HEIGHT)

const partOf = (el: HTMLElement | null) => el?.closest('[data-part]') ?? null
function fit() {
  const el = root.value
  const part = partOf(el)
  if (!el || !part) return
  // Its bottom is what is fixed, on top of the field.
  const room = el.getBoundingClientRect().bottom - part.getBoundingClientRect().top - GAP
  maxHeight.value = Math.max(MIN_HEIGHT, Math.min(MAX_HEIGHT, room))
}
const resizes = new ResizeObserver(fit)
onMounted(() => {
  fit()
  const part = partOf(root.value)
  if (part) resizes.observe(part)
})
// An error that came or went under the field moves it.
onUpdated(fit)
onBeforeUnmount(() => resizes.disconnect())

// By what is in it: the rows are made anew whenever any conversation changes, and a reader who
// scrolled the list would be taken back.
watch([() => props.active, () => props.rows.map((row) => row.id).join('\n')], async () => {
  await nextTick()
  root.value?.querySelector('[aria-selected=true]')?.scrollIntoView?.({ block: 'nearest' })
})
</script>

<template>
  <div
    :id="listId"
    ref="root"
    role="listbox"
    :aria-label="texts.earlierConversations"
    :aria-busy="busy"
    class="scroll-thin absolute bottom-full left-0 z-[6] mb-1.5 w-full max-w-[420px] overflow-y-auto rounded-lg border border-line bg-surface py-1 shadow-md"
    :style="{ maxHeight: `${maxHeight}px` }"
    data-test="earlier-menu"
    @mousedown.prevent
  >
    <p
      v-if="status"
      :role="status.error ? 'alert' : 'status'"
      class="px-3 py-1.5 text-[13px] break-words"
      :class="status.error ? 'text-error' : 'text-muted'"
      data-test="earlier-status"
    >
      {{ status.text }}
    </p>
    <div
      v-for="(row, i) in rows"
      :id="optionId(i)"
      :key="row.id"
      role="option"
      :aria-selected="i === active"
      :aria-disabled="busy"
      class="flex min-w-0 flex-col px-3 py-1.5"
      :class="[
        i === active ? 'bg-sunken' : '',
        busy ? 'opacity-50' : 'cursor-pointer hover:bg-surface-hover',
      ]"
      data-test="earlier-option"
      :data-id="row.id"
      @mousedown.prevent="emit('pick', row)"
    >
      <span class="truncate text-[13px] text-fg" data-test="earlier-title">{{ row.title }}</span>
      <span class="flex min-w-0 items-center gap-2 text-[12.5px] text-muted">
        <span class="truncate" data-test="earlier-time">{{ row.time }}</span>
        <span v-if="row.inSidebar" class="shrink-0" data-test="earlier-in-sidebar">{{
          texts.inSidebar
        }}</span>
      </span>
    </div>
  </div>
</template>
