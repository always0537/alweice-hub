<script setup lang="ts">
import { ref } from 'vue'
import EnlargedDialog from './EnlargedDialog.vue'
import PictureFrame from './PictureFrame.vue'
import { PLACEHOLDER_PX } from './picture'

defineProps<{ id: string; title: string }>()
const emit = defineEmits<{ close: []; navigated: [] }>()

const ready = ref(false)
const height = ref(PLACEHOLDER_PX)
const noLimit = () => Infinity
</script>

<template>
  <EnlargedDialog :title="title" @close="emit('close')">
    <PictureFrame
      :id="id"
      :title="title"
      :max="noLimit"
      enlarged
      :height="height"
      :class="ready ? '' : 'invisible'"
      @ready="ready = true"
      @height="(h) => (height = h)"
      @navigated="emit('navigated')"
      @close="emit('close')"
    />
  </EnlargedDialog>
</template>
