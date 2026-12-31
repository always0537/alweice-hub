<script setup lang="ts">
import type { Session } from '../../api'
import { texts } from '../../texts'
import MoreMenu from './MoreMenu.vue'

const props = defineProps<{
  session: Session
  ending: boolean
  endError: string
}>()
const emit = defineEmits<{ end: [] }>()
</script>

<template>
  <div
    class="flex min-h-[56px] items-center justify-between gap-3 rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-fg-2"
    data-test="returning"
  >
    <span class="flex min-w-0 items-center gap-2.5" role="status">
      <span class="mark mark-working" aria-hidden="true" />
      <span class="truncate" data-test="returning-text">{{ texts.returning }}</span>
    </span>
    <MoreMenu
      :session="props.session"
      can-end
      :ending="props.ending"
      :end-error="props.endError"
      @end="emit('end')"
    />
  </div>
</template>
