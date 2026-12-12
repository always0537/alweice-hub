<script setup lang="ts">
// A picture filling the window (PRD-24 decision 8): a native <dialog> shown with showModal() (the
// page behind it inert, Escape closes it, as Modal.vue), the whole window wide and high and
// scrolled as a whole. It holds an iframe of its own (a new token, its own loads and height, no
// upper limit); the card's iframe is never moved here. Escape pressed inside the picture closes
// it too (I5). A page that navigates away here closes it and is reported (`navigated`), so the
// card puts its own frame away as well. Focus goes back to the card's Enlarge button (`close`
// leaves that to the card, which knows the button).
import { onMounted, ref, useTemplateRef } from 'vue'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import PictureFrame from './PictureFrame.vue'
import { PLACEHOLDER_PX } from './picture'

defineProps<{ id: string; title: string }>()
const emit = defineEmits<{ close: []; navigated: [] }>()

const dialogEl = useTemplateRef<HTMLDialogElement>('dialog')
const ready = ref(false)
const height = ref(PLACEHOLDER_PX)
const noLimit = () => Infinity

onMounted(() => dialogEl.value?.showModal())
</script>

<template>
  <dialog
    ref="dialog"
    class="scroll-thin m-0 h-dvh max-h-none w-screen max-w-none overflow-auto border-0 bg-surface p-0 text-fg backdrop:bg-scrim"
    :aria-label="title"
    data-test="picture-enlarged"
    @cancel.prevent="emit('close')"
    @close="emit('close')"
  >
    <button
      type="button"
      class="fixed top-2 right-2 z-[1] inline-grid min-h-11 min-w-11 place-items-center rounded-lg border border-line bg-surface text-muted shadow-md hover:bg-surface-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none"
      :aria-label="texts.close"
      data-test="picture-close"
      @click="emit('close')"
    >
      <Icon name="close" />
    </button>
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
  </dialog>
</template>
