<script setup lang="ts">
// A picture filling the window: a native <dialog> shown with showModal() (the page behind it
// inert, Escape closes it, as Modal.vue), the whole window wide and high and scrolled as a whole,
// with a Close button. The picture is the slot's. Where the focus goes after `close` is up to
// whoever opened it, which knows the button.
import { onMounted, useTemplateRef } from 'vue'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

defineProps<{ title: string }>()
const emit = defineEmits<{ close: [] }>()

const dialogEl = useTemplateRef<HTMLDialogElement>('dialog')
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
    <slot />
  </dialog>
</template>
