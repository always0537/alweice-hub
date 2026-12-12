<script setup lang="ts">
// How much runs in the background of a conversation, at the end of its card's second line: an
// icon and the number, nothing when none runs. The tooltip and the accessible name say what runs,
// by kind (`2 subagents · 1 shell`); what each piece of work is called is not shown.
import { computed } from 'vue'
import type { BackgroundItem } from '../../api'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const { items } = defineProps<{ items: BackgroundItem[] }>()

const detail = computed(() => texts.backgroundDetail(items))
</script>

<template>
  <span
    v-if="items.length > 0"
    class="ml-auto flex shrink-0 items-center gap-0.5 font-mono text-[11px] text-rail-faint"
    role="img"
    :aria-label="detail"
    :data-tip="detail"
    data-test="background-count"
  >
    <Icon name="layers" :size="12" /><span>{{ items.length }}</span>
  </span>
</template>
