<script setup lang="ts">
// The page is not trusted: no same-origin, popups, top navigation or forms in `sandbox`.
// Moving an iframe in the page loads it again, which would count as navigating.
import { useTemplateRef } from 'vue'
import { useMachine } from './machine'
import { usePictureFrame } from './usePictureFrame'

const props = defineProps<{
  id: string
  title: string
  max: () => number
  enlarged: boolean
  height: number
}>()

const emit = defineEmits<{ ready: []; height: [height: number]; navigated: []; close: [] }>()

const frame = useTemplateRef<HTMLIFrameElement>('frame')
const { src, onLoad } = usePictureFrame({
  id: props.id,
  machine: useMachine().value,
  frame,
  max: props.max,
  enlarged: props.enlarged,
  onReady: () => emit('ready'),
  onHeight: (h) => emit('height', h),
  onNavigated: () => emit('navigated'),
  onClose: () => emit('close'),
})
</script>

<template>
  <iframe
    ref="frame"
    sandbox="allow-scripts"
    referrerpolicy="no-referrer"
    :src="src"
    :title="title"
    class="block w-full border-0"
    :style="{ height: `${height}px` }"
    @load="onLoad"
  />
</template>
