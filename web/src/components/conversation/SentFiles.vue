<script setup lang="ts">
import MessageFile from './MessageFile.vue'

defineProps<{ paths: string[]; searched?: boolean }>()
</script>

<template>
  <ul class="flex max-w-full flex-wrap justify-end gap-2" data-test="sent-files">
    <li v-for="(path, i) in paths" :key="i" class="flex max-w-full min-w-0">
      <MessageFile :path="path" :searched="searched" />
    </li>
  </ul>
</template>
