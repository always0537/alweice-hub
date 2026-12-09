<script setup lang="ts">
// A session's status as a shape and a color (.mark-* in style.css), so it reads without color
// vision; the tooltip and the accessible name say it in words.
import { texts } from '../../texts'

export type MarkStatus = 'working' | 'idle' | 'waiting' | 'ended'

defineProps<{ status: MarkStatus }>()
</script>

<template>
  <span
    :class="['mark', `mark-${status}`]"
    role="img"
    :aria-label="texts.statusMark[status]"
    :data-tip="texts.statusMark[status]"
  />
</template>
