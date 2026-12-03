<script setup lang="ts">
import { computed } from 'vue';
import { agentLogos } from '../agentLogos';
import Icon from './Icon.vue';

const { kind, size = 14 } = defineProps<{ kind: string; size?: number }>();
const logo = computed(() => agentLogos[kind]);
</script>

<template>
  <svg v-if="logo" class="shrink-0" :width="size" :height="size" :viewBox="logo.viewBox" aria-hidden="true">
    <path :d="logo.path" :fill="logo.color" />
  </svg>
  <Icon v-else name="terminal" :size="size" />
</template>
