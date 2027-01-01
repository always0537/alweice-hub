<script setup lang="ts">
import { ref } from 'vue'
import { texts } from '../../texts'
import EnlargedDialog from './EnlargedDialog.vue'
import PictureFrame from './PictureFrame.vue'
import { PLACEHOLDER_PX } from './picture'
import { useLoadingText } from './usePictureFrame'

defineProps<{ id: string; title: string }>()
const emit = defineEmits<{ close: []; navigated: [] }>()

const ready = ref(false)
const loadingText = useLoadingText()
const height = ref(PLACEHOLDER_PX)
const noLimit = () => Infinity
</script>

<template>
  <EnlargedDialog :title="title" @close="emit('close')">
    <p
      v-if="!ready && loadingText"
      class="fixed inset-0 grid place-items-center text-[13.5px] text-muted"
      data-test="picture-loading"
    >{{ texts.loading }}</p>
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
