<script setup lang="ts">
// Which marketplace a plugin is from, beside its name.
defineProps<{ name: string }>()
</script>

<template>
  <span
    class="max-w-full min-w-0 rounded-md border border-line-strong px-1.5 text-xs break-words text-fg-2"
    data-test="plugin-marketplace"
  >
    {{ name }}
  </span>
</template>
