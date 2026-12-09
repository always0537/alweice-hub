<script setup lang="ts">
// A prompt waiting for the turn before it to end: the user's words as typed, marked Queued.
import { texts } from '../../texts'

defineProps<{ text: string }>()
</script>

<template>
  <li data-item="queued" data-test="item" class="flex min-w-0 flex-col">
    <div class="my-1 flex max-w-[80%] flex-col items-end gap-1 self-end max-md:max-w-[92%]">
      <!-- No whitespace around the text: pre-wrap would show it -->
      <p
        class="rounded-xl border border-dashed border-line-strong bg-surface px-3.5 py-2.5 text-[14px] leading-[1.6] break-words whitespace-pre-wrap text-fg-2"
        data-test="item-text"
      >{{ text }}</p>
      <span class="text-[12px] text-faint" data-test="queued">{{ texts.queued }}</span>
    </div>
  </li>
</template>
