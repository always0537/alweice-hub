<script setup lang="ts">
// The work still running in the background of a live conversation, as a card above the composer
// and the Tasks card (PRD-20): shown while there is any, its title the count by kind. It starts
// closed (the conversation view gives it a new instance for another session) and opens to one row
// for each piece of work, in the order the agent lists them: its name (the description, or its
// kind when there is none; the whole text on hover), its kind, how long it has run (counted every
// second while open) and, when the agent can stop it, Stop (not with `viewOnly`, in another Hub's
// conversation). Stop shows "Stopping…" until the row
// goes or for 10 seconds from the press; a refusal shows under the row. The rows are the
// session's `background`, shown as text only.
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
// Elapsed times count from this, moved every second while the card is open.
const now = useNow(computed(() => (open.value ? 1000 : null)))

/** A row's Stop: pressed and not answered or gone yet, and why the agent refused. */
type RowState = { stopping: boolean; error: string; timer?: ReturnType<typeof setTimeout> }
const rows = reactive(new Map<string, RowState>())

function rowOf(id: string): RowState | undefined {
  return rows.get(id)
}

/** The row's state, while it is still the one a press made (not gone and pressed again since). */
function stillOf(id: string, made: RowState): RowState | undefined {
  const row = rows.get(id)
  return row !== undefined && toRaw(row) === made ? row : undefined
}

/** What a row is called: its description, or its kind when the description is blank. */
function nameOf(item: BackgroundItem): string {
  return item.description.trim() === '' ? texts.backgroundKind[item.kind] : item.description
}

// A row that goes takes its state with it: back with the same id, it starts afresh.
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

// Why it could not be stopped is over once it can be again.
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
  // Stays "Stopping…" until the row goes; back to Stop after the wait in any case.
  row.timer = setTimeout(() => {
    const current = stillOf(id, row)
    if (current) current.stopping = false
  }, STOP_WAIT_MS)
  try {
    await stopBackgroundTask(props.sessionId, id, machine.value)
  } catch (e) {
    // Not reached (the app shows that) leaves Stopping to the wait.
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
