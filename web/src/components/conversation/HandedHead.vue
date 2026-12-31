<script setup lang="ts">
import { texts } from '../../texts'
import type { Handed } from './handed'

defineProps<{ handed: Handed; searched?: boolean }>()
</script>

<template>
  <div class="flex min-w-0 flex-col gap-1 text-[13px]">
    <p class="break-words text-muted" data-test="handed-from">
      <span class="font-medium text-fg-2" :data-find="searched ? '' : undefined">{{
        handed.worker
      }}</span>
      {{ texts.workerAsks }}
    </p>
    <template v-if="handed.note !== null">
      <span class="text-[12px] text-faint">{{ texts.leadsNote }}</span>
      <p
        class="break-words whitespace-pre-wrap text-fg"
        data-test="handed-note"
        v-text="handed.note"
      />
    </template>
    <p
      v-if="handed.whyNot !== null && handed.result === null"
      class="text-muted"
      data-test="handed-why-not"
    >
      {{ handed.whyNot }}
    </p>
  </div>
</template>
