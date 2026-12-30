<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, toRaw, watch } from 'vue'
import { ApiError, stopBackgroundTask, type BackgroundItem } from '../../api'
import { useNow } from '../../now'
import { useMachine } from './machine'
import { texts } from '../../texts'
import DockCard from './DockCard.vue'
import { STOP_WAIT_MS } from './stop'

const props = defineProps<{ sessionId: string; items: BackgroundItem[]; viewOnly?: boolean }>()
const machine = useMachine()

const open = ref(false)
const now = useNow(computed(() => (open.value ? 1000 : null)))

type RowState = { stopping: boolean; error: string; timer?: ReturnType<typeof setTimeout> }
const rows = reactive(new Map<string, RowState>())

function rowOf(id: string): RowState | undefined {
  return rows.get(id)
}

function stillOf(id: string, made: RowState): RowState | undefined {
  const row = rows.get(id)
  return row !== undefined && toRaw(row) === made ? row : undefined
}

function nameOf(item: BackgroundItem): string {
  return item.description.trim() === '' ? texts.backgroundKind[item.kind] : item.description
}

watch(
  () => props.items.map((i) => i.id),
  (ids) => {
    const listed = new Set(ids)
    for (const [id, row] of rows) {
      if (listed.has(id)) continue
      clearTimeout(row.timer)
      rows.delete(id)
    }
  },
)

watch(
  () => props.viewOnly,
  (now) => {
    if (!now) for (const row of rows.values()) row.error = ''
  },
)

onBeforeUnmount(() => {
  for (const row of rows.values()) clearTimeout(row.timer)
})

async function stop(id: string) {
  if (rowOf(id)?.stopping) return
  clearTimeout(rowOf(id)?.timer)
  const row: RowState = { stopping: true, error: '' }
  rows.set(id, row)
  row.timer = setTimeout(() => {
    const current = stillOf(id, row)
    if (current) current.stopping = false
  }, STOP_WAIT_MS)
  try {
    await stopBackgroundTask(props.sessionId, id, machine.value)
  } catch (e) {
    const current = stillOf(id, row)
    if (!(e instanceof ApiError) || !current) return
    clearTimeout(current.timer)
    current.stopping = false
    current.error = texts.couldntStop(e.message)
  }
}
</script>

<template>
  <DockCard
    v-if="items.length > 0"
    v-model:open="open"
    test-id="background-dock"
    icon="layers"
    :show-label="texts.showBackground"
    :hide-label="texts.hideBackground"
  >
    <template #title>{{ texts.backgroundDetail(items) }}</template>
    <ol
      class="scroll-thin flex max-h-[148px] flex-col overflow-y-auto px-3 py-1 text-[13.5px]"
      data-test="background-list"
    >
      <li v-for="item in items" :key="item.id" data-test="background-item">
        <div class="flex min-h-7 min-w-0 items-center gap-2">
          <span
            class="min-w-0 flex-1 truncate text-fg-2"
            :data-tip="nameOf(item)"
            data-test="background-name"
            >{{ nameOf(item) }}</span
          >
          <span class="shrink-0 text-[12px] text-faint" data-test="background-kind">{{
            texts.backgroundKind[item.kind]
          }}</span>
          <span
            v-if="item.startedAt !== null"
            class="shrink-0 text-[12px] text-faint tabular-nums"
            data-test="background-elapsed"
            >{{ texts.elapsed(now - item.startedAt) }}</span
          >
          <button
            v-if="item.stoppable === true && !viewOnly"
            type="button"
            class="inline-flex h-6 shrink-0 items-center rounded-md px-2 text-[12.5px] text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none disabled:cursor-default disabled:text-faint disabled:hover:bg-transparent motion-reduce:transition-none"
            :aria-label="rowOf(item.id)?.stopping ? texts.stopping : texts.stop"
            :disabled="rowOf(item.id)?.stopping ?? false"
            data-test="background-stop"
            @click="stop(item.id)"
          >
            {{ rowOf(item.id)?.stopping ? texts.stopping : texts.stop }}
          </button>
        </div>
        <p
          v-if="rowOf(item.id)?.error"
          role="alert"
          class="text-[13px] text-error"
          data-test="background-stop-error"
        >
          {{ rowOf(item.id)?.error }}
        </p>
      </li>
    </ol>
  </DockCard>
</template>
