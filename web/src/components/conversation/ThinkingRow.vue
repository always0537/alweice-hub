<script setup lang="ts">
// The agent's thinking as one row (PRD-12): `Thinking`, or `Thinking…` while it is still coming.
// It starts folded, also while it grows; opened, it shows the thinking as plain text (never as
// Markdown or HTML). Whether it is open is this row's own state, apart from the turns' and
// groups'. Search skips it: nothing here is marked `data-find`.
import { ref } from 'vue'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

defineProps<{
  text: string
  /** Whether the agent is still thinking it. */
  streaming: boolean
}>()

const open = ref(false)
</script>

<template>
  <div class="flex min-w-0 flex-col">
    <button
      type="button"
      class="group/row flex min-h-[26px] w-full items-center gap-2 rounded-md text-left text-[14px] focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
      :aria-expanded="open"
      :aria-label="open ? texts.hideThinking : texts.showThinking"
      data-test="thinking-toggle"
      @click="open = !open"
    >
      <Icon
        name="chevron"
        :size="13"
        class="shrink-0 text-faint transition-transform duration-150 motion-reduce:transition-none"
        :class="open ? 'rotate-90' : ''"
      />
      <span class="min-w-0 truncate text-faint transition-colors duration-100 group-hover/row:text-fg">{{ streaming ? texts.thinkingNow : texts.thinking }}</span>
    </button>
    <!-- No whitespace around the text: pre-wrap would show it -->
    <p
      v-if="open"
      class="mt-1 border-l border-line pl-3 text-[13.5px] leading-[1.6] break-words whitespace-pre-wrap text-fg-2"
      data-test="thinking-text"
    >{{ text }}</p>
  </div>
</template>
