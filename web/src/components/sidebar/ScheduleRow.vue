<script setup lang="ts">
import { computed } from 'vue'
import type { Schedule } from '../../api'
import { machineUnusable } from '../../machines'
import { lastResult, nextText, nowText } from '../../scheduleWords'
import { openSchedule } from '../../ui'

const { schedule, now } = defineProps<{ schedule: Schedule; now: number }>()

const isDimmed = computed(() => machineUnusable(schedule.machine))
const next = computed(() => nowText(schedule) ?? nextText(schedule, now))
const last = computed(() => lastResult(schedule))
</script>

<template>
  <li :class="isDimmed ? 'opacity-55' : ''" :data-offline="isDimmed || undefined">
    <button
      type="button"
      class="flex w-full min-w-0 flex-col gap-0.5 rounded-md px-2 py-1 text-left hover:bg-rail-raise"
      data-test="schedule"
      @click="openSchedule(schedule.id)"
    >
      <span class="w-full truncate text-[13px] text-rail-fg" data-test="schedule-name">{{
        schedule.name
      }}</span>
      <span class="flex w-full min-w-0 gap-1.5 text-[11.5px] text-rail-muted">
        <span v-if="next !== ''" class="min-w-0 truncate" data-test="schedule-next">{{ next }}</span>
        <span
          class="ml-auto shrink-0"
          :class="last.isFailure ? 'text-error' : 'text-rail-faint'"
          data-test="schedule-last"
          >{{ last.text }}</span
        >
      </span>
    </button>
  </li>
</template>
