<script setup lang="ts">
import type { CompactionTrigger } from '../../api'
import { texts } from '../../texts'

defineProps<{ trigger: CompactionTrigger }>()
</script>

<template>
  <div role="separator" class="my-2 flex items-center gap-3" data-test="compaction-divider">
    <span class="h-px flex-1 bg-line" aria-hidden="true" />
    <span class="shrink-0 text-[12px] whitespace-nowrap text-faint">{{ texts.compacted(trigger) }}</span>
    <span class="h-px flex-1 bg-line" aria-hidden="true" />
  </div>
</template>
