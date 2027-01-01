<script setup lang="ts">
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import GroupRow from './GroupRow.vue'
import type { ScheduleGroup } from './model'
import ScheduleRow from './ScheduleRow.vue'

defineProps<{ group: ScheduleGroup; now: number }>()
const emit = defineEmits<{ toggle: [] }>()
</script>

<template>
  <GroupRow
    kind="schedules"
    :label="texts.schedules(group.schedules.length)"
    :workspace="null"
    :collapsed="group.collapsed"
    :count="null"
    :worst="null"
    @toggle="emit('toggle')"
  >
    <template #icon>
      <Icon name="clock" :size="14" class="shrink-0 text-rail-faint" />
    </template>
  </GroupRow>
  <ul v-if="!group.collapsed" class="ml-1.5 flex flex-col border-l border-rail-line pl-2">
    <ScheduleRow v-for="s in group.schedules" :key="s.id" :schedule="s" :now="now" />
  </ul>
</template>
