<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef } from 'vue'
import { useNow } from '../../now'
import {
  approvePull,
  choosePull,
  mergePull,
  pullsInOrder,
  pullsState,
  refreshPulls,
  stopChoosing,
  togglePull,
} from '../../pulls'
import { texts } from '../../texts'
import { RIGHT_PANEL_WIDTH } from '../../workspace/layout'
import { iconButton } from '../files/iconButton'
import Icon from '../ui/Icon.vue'
import PullRow from './PullRow.vue'
import { useKeptPlace } from './useKeptPlace'

const PERSON_WIDTH = 26
const BESIDE_PEOPLE = 104

const list = useTemplateRef<HTMLElement>('list')
useKeptPlace(list)
const now = useNow(30_000)

const width = ref(0)
const measure = () => (width.value = list.value?.clientWidth ?? 0)
const resizer = new ResizeObserver(measure)
onMounted(() => {
  measure()
  resizer.observe(list.value!)
})
onBeforeUnmount(() => resizer.disconnect())
const room = computed(() =>
  Math.floor(((width.value || RIGHT_PANEL_WIDTH.min) - BESIDE_PEOPLE) / PERSON_WIDTH),
)

const hosts = computed(() => pullsState.list?.hosts ?? [])
const problems = computed(() =>
  hosts.value.flatMap(({ id, name, problem }) =>
    problem === null ? [] : [{ id, text: texts.cantReadHost(name, problem) }],
  ),
)
const message = computed(() => {
  if (pullsInOrder.value.length > 0) return null
  if (hosts.value.some(({ readAt, problem }) => readAt === null && problem === null)) {
    return texts.loading
  }
  return problems.value.length > 0 ? null : texts.noPulls
})
</script>

<template>
  <div class="flex min-h-0 min-w-0 flex-1 flex-col" data-test="pulls-view">
    <header class="flex shrink-0 items-center gap-2 border-b border-line py-1 pr-1.5 pl-3">
      <h2 class="min-w-0 flex-1 truncate text-[12.5px] font-medium text-fg-2">
        {{ texts.pulls }}
      </h2>
      <button
        type="button"
        :class="iconButton()"
        :aria-label="texts.refresh"
        :data-tip="texts.refresh"
        data-test="pulls-refresh"
        @click="refreshPulls(0)"
      >
        <Icon name="refresh" :size="14" />
      </button>
    </header>
    <p
      v-for="{ id, text } in problems"
      :key="id"
      class="shrink-0 border-b border-line px-3 py-2 text-xs break-words text-error"
      role="status"
      data-test="pulls-problem"
    >
      {{ text }}
    </p>
    <div
      ref="list"
      class="scroll-thin min-h-0 flex-1 overflow-x-hidden overflow-y-auto outline-none [overflow-anchor:none]"
      role="group"
      :aria-label="texts.pulls"
      tabindex="-1"
      data-test="pulls-list"
    >
      <p v-if="message" class="p-3 text-[13px] text-muted" role="status" data-test="pulls-message">
        {{ message }}
      </p>
      <ul v-else class="m-0 list-none p-0">
        <PullRow
          v-for="pull in pullsInOrder"
          :key="pull.key"
          :pull="pull"
          :now="now"
          :room="room"
          :is-open="pullsState.open.has(pull.key)"
          :choosing="pullsState.choosing?.key === pull.key ? pullsState.choosing : null"
          :is-busy="pullsState.busy.has(pull.key)"
          :note="pullsState.notes.get(pull.key) ?? null"
          @toggle="togglePull(pull.key)"
          @choose="choosePull(pull)"
          @cancel="stopChoosing"
          @approve="approvePull(pull)"
          @merge="mergePull(pull)"
        />
      </ul>
    </div>
  </div>
</template>
