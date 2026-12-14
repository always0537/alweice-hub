<script setup lang="ts">
// One picture's sandboxed iframe (PRD-24 I2, I5, ADR-24-4): `sandbox="allow-scripts"` (no
// same-origin, popups, top navigation or forms) on top of the page's own CSP sandbox, no referrer,
// and a token of its own in `src`. Its height is the parent's (`height`); it tells the parent the
// governed heights its page reports, when it is ready, when it navigated away (to be taken off)
// and, in the enlarged view, Escape. Once mounted it must not move in the page: moving an iframe
// loads it again, which counts as navigating; to show it elsewhere, mount a new one.
import { useTemplateRef } from 'vue'
import { useMachine } from './machine'
import { usePictureFrame } from './usePictureFrame'

const props = defineProps<{
  id: string
  /** The card's title, for assistive technology. */
  title: string
  /** The highest height the frame may get now (`Infinity` for none). */
  max: () => number
  enlarged: boolean
  /** The height it is shown at. */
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
