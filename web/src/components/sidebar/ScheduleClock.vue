<script setup lang="ts">
import { computed } from 'vue'
import type { Schedule } from '../../api'
import { texts } from '../../texts'
import { openSchedule } from '../../ui'
import Icon from '../ui/Icon.vue'

const { schedule, next } = defineProps<{ schedule: Schedule; next: string }>()

const label = computed(() => texts.scheduleClock(schedule.name, next))
</script>

<template>
  <button
    type="button"
    class="flex h-6 items-center gap-1 rounded-md px-1 text-[11px] text-rail-muted hover:bg-rail-active hover:text-rail-fg"
    :aria-label="label"
    :data-tip="label"
    data-test="session-clock"
    @click="openSchedule(schedule.id)"
  >
    <Icon name="clock" :size="12" class="shrink-0" /><span class="truncate">{{ next }}</span>
  </button>
</template>
