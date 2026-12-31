<script setup lang="ts">
import { computed } from 'vue'
import { serviceLogos } from './serviceLogos'

const { service, size = 16 } = defineProps<{ service: string; size?: number }>()
const paths = computed(() => (Object.hasOwn(serviceLogos, service) ? serviceLogos[service] : undefined))
</script>

<template>
  <svg
    v-if="paths"
    class="shrink-0 text-fg"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    aria-hidden="true"
  >
    <path v-for="{ path, color } in paths" :key="path" :d="path" :fill="color" />
  </svg>
</template>
