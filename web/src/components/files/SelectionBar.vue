<script setup lang="ts">
// The bar at the bottom of a file list while its items are selected (PRD-38 C6a): how many, the
// actions on the bar that can be done on every one of them, as icons, those that delete between
// two lines, and ✕ to clear the selection (and leave touch's selection mode). What does not fit on
// one line (a narrow panel) goes on the next. An action that fails says why here until the next
// one.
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
  type BarAction,
} from '../../files/treeActions'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { iconButton, iconDivider } from './iconButton'

const pane = usePane()
const machine = computed(() => pane.location?.machine ?? null)
const rows = computed(() => (machine.value === null ? [] : selectedRows(machine.value, pane.id)))
const shown = computed(() => rows.value.length > 0 || selectMode(pane.id))
const ctx = computed(() =>
  machine.value === null ? null : contextOf(machine.value, 'bar', pane.id),
)
const actions = computed(() => (ctx.value ? barActionsFor(rows.value, ctx.value) : []))

/** Whether a line goes before action `i`: where those that delete start, and where they end. */
function lineBefore(i: number): boolean {
  const deletes = actions.value[i]?.deletes !== undefined
  const before = actions.value[i - 1]
  return before !== undefined && deletes !== (before.deletes !== undefined)
}

const hrefOf = (a: BarAction) => (ctx.value ? a.href?.(rows.value, ctx.value) : undefined)

function run(a: BarAction) {
  actionError.value = null
  const c = ctx.value
  if (c && hrefOf(a) === undefined) void runAction(a, [...rows.value], c)
}

const btn = (a: BarAction) => iconButton(a.deletes === 'for-good' ? 'danger' : 'plain')
</script>

<template>
  <div
    v-if="shown"
    class="flex flex-col gap-1 border-t border-line px-2 py-1.5 text-[12.5px]"
    data-test="selection-bar"
  >
    <div class="flex flex-wrap items-center gap-0.5" data-test="selection-actions">
      <span class="relative min-w-max flex-1 pl-1">
        <span class="font-semibold tabular-nums" aria-hidden="true" data-test="selection-number">{{
          rows.length
        }}</span>
        <span class="sr-only" role="status" data-test="selection-count">{{
          texts.nSelected(rows.length)
        }}</span>
      </span>
      <template v-for="(a, i) in actions" :key="a.id">
        <span v-if="lineBefore(i)" :class="iconDivider" aria-hidden="true" data-test="selection-line" />
        <a
          v-if="hrefOf(a) !== undefined"
          :class="btn(a)"
          :href="hrefOf(a)"
          download
          :aria-label="a.label(rows)"
          :data-tip="a.label(rows)"
          :data-action="a.id"
          @click="run(a)"
        >
          <Icon :name="a.icon" />
        </a>
        <button
          v-else
          type="button"
          :class="btn(a)"
          :aria-label="a.label(rows)"
          :data-tip="a.label(rows)"
          :data-action="a.id"
          @click="run(a)"
        >
          <Icon :name="a.icon" />
        </button>
      </template>
      <span
        v-if="actions.at(-1)?.deletes"
        :class="iconDivider"
        aria-hidden="true"
        data-test="selection-line"
      />
      <button
        type="button"
        :class="iconButton()"
        :aria-label="texts.clearSelection"
        :data-tip="texts.clearSelection"
        data-test="selection-clear"
        @click="clearSelection"
      >
        <Icon name="close" />
      </button>
    </div>
    <p v-if="actionError" role="alert" class="px-1 text-error" data-test="selection-error">
      {{ actionError }}
    </p>
  </div>
</template>
