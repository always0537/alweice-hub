<script setup lang="ts">
// The bar at the bottom of a file list while its items are selected (PRD-38 C6a): how many, the
// actions on the bar that can be done on every one of them, and ✕ to clear the selection (and
// leave touch's selection mode). What does not fit on one line (a phone, a narrow panel) goes on
// the next. An action that fails says why here until the next one.
import { computed } from 'vue'
import { usePane } from '../../files/panes'
import {
  actionError,
  barActionsFor,
  clearSelection,
  contextOf,
  selectedRows,
  selectMode,
  runAction,
  type RowAction,
} from '../../files/treeActions'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const pane = usePane()
const machine = computed(() => pane.location?.machine ?? null)
const rows = computed(() => (machine.value === null ? [] : selectedRows(machine.value, pane.id)))
const shown = computed(() => rows.value.length > 0 || selectMode(pane.id))
const ctx = computed(() =>
  machine.value === null ? null : contextOf(machine.value, 'bar', pane.id),
)
const actions = computed(() => (ctx.value ? barActionsFor(rows.value, ctx.value) : []))

const hrefOf = (a: RowAction) => (ctx.value ? a.href?.(rows.value, ctx.value) : undefined)

function run(a: RowAction) {
  actionError.value = null
  const c = ctx.value
  if (c && hrefOf(a) === undefined) void runAction(a, [...rows.value], c)
}

const btn =
  'inline-flex h-6 shrink-0 items-center rounded-md border border-line px-2 text-[11.5px] font-medium text-fg hover:bg-sunken'
</script>

<template>
  <div
    v-if="shown"
    class="flex flex-col gap-1 border-t border-line px-3 py-2 text-[12.5px]"
    data-test="selection-bar"
  >
    <div class="flex flex-wrap items-center gap-1.5">
      <span class="min-w-max flex-1" role="status" data-test="selection-count">{{
        texts.nSelected(rows.length)
      }}</span>
      <template v-for="a in actions" :key="a.id">
        <a
          v-if="hrefOf(a) !== undefined"
          :class="btn"
          :href="hrefOf(a)"
          download
          :data-action="a.id"
          @click="run(a)"
          >{{ a.label(rows) }}</a
        >
        <button v-else type="button" :class="btn" :data-action="a.id" @click="run(a)">
          {{ a.label(rows) }}
        </button>
      </template>
      <button
        type="button"
        class="inline-grid size-6 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg"
        :aria-label="texts.clearSelection"
        :data-tip="texts.clearSelection"
        data-test="selection-clear"
        @click="clearSelection"
      >
        <Icon name="close" />
      </button>
    </div>
    <p v-if="actionError" role="alert" class="text-error" data-test="selection-error">
      {{ actionError }}
    </p>
  </div>
</template>
