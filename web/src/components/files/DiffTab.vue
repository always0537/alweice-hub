<script setup lang="ts">
import { computed } from 'vue'
import { texts } from '../../texts'
import { fullPathOf, type Tab } from '../../workspace/tabs'

const { tab } = defineProps<{ tab: Tab & { kind: 'diff' } }>()

const path = computed(() => fullPathOf(tab))
</script>

<template>
  <section class="flex min-h-0 flex-1 flex-col" data-test="diff-tab">
    <header class="flex shrink-0 items-baseline gap-2 border-b border-line px-4 py-1.5 text-[12.5px]">
      <h2 class="min-w-0 font-mono break-all text-fg" data-test="diff-path">{{ path }}</h2>
    </header>
    <div
      tabindex="0"
      role="region"
      :aria-label="path"
      class="scroll-thin min-h-0 flex-1 overflow-auto focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
      data-content-focus
      data-test="diff-body"
    >
      <p class="p-6 text-[13.5px] text-muted" data-test="diff-loading">{{ texts.loading }}</p>
    </div>
  </section>
</template>
