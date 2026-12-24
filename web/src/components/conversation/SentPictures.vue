<script setup lang="ts">
// The pictures the user sent with a message (PRD-51), over its text.
import { texts } from '../../texts'
import SentPicture from './SentPicture.vue'

defineProps<{ ids: string[] }>()
</script>

<template>
  <ul class="flex max-w-full flex-wrap justify-end gap-2" data-test="sent-pictures">
    <li v-for="(id, i) in ids" :key="id">
      <SentPicture :id="id" :title="texts.pictureNumber(i + 1)" />
    </li>
  </ul>
</template>
