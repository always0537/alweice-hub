<script setup lang="ts">
import type { SessionStatus } from '../../sessions'
import { texts } from '../../texts'

defineProps<{ status: SessionStatus }>()
</script>

<template>
  <span
    :class="['mark', `mark-${status}`]"
    role="img"
    :aria-label="texts.statusMark[status]"
    :data-tip="texts.statusMark[status]"
  />
</template>
