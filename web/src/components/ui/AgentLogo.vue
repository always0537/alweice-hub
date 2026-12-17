<script setup lang="ts">
// The brand mark of an agent kind; a terminal icon for a kind without one.
import { computed } from 'vue'
import { agentLogos } from './agentLogos'
import Icon from './Icon.vue'

const { kind, size = 14 } = defineProps<{ kind: string; size?: number }>()
const logo = computed(() => (Object.hasOwn(agentLogos, kind) ? agentLogos[kind] : undefined))
</script>

<template>
  <svg
    v-if="logo"
    class="shrink-0"
    :width="size"
    :height="size"
    :viewBox="logo.viewBox"
    aria-hidden="true"
  >
    <path :d="logo.path" :fill="logo.color" class="text-fg" />
  </svg>
  <Icon v-else name="terminal" :size="size" />
</template>
