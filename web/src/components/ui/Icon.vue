<script setup lang="ts">
// A 16×16 line icon from icons.ts. v-html is allowed here only because the paths are constants.
import { iconPaths, type IconName } from './icons'

const { name, size = 16 } = defineProps<{ name: IconName; size?: number }>()
</script>

<template>
  <svg
    class="shrink-0"
    :width="size"
    :height="size"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    stroke-width="1.6"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
    v-html="iconPaths[name]"
  />
</template>
