<script setup lang="ts">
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
