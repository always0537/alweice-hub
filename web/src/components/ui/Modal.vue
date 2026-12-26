<script setup lang="ts">
// A modal dialog on the native <dialog>: showModal() keeps the page behind it inert, Escape and a
// click on the backdrop close it, and focus goes back to where it was once it is gone.
import { onBeforeUnmount, onMounted, useId, useTemplateRef } from 'vue'
import { texts } from '../../texts'
import Icon from './Icon.vue'

// `panes`: larger, always of the same size, and what is in it does its own scrolling (Settings).
const {
  title,
  wide = false,
  panes = false,
} = defineProps<{ title: string; wide?: boolean; panes?: boolean }>()
const emit = defineEmits<{ close: [] }>()
defineSlots<{ default(): unknown; footer?(): unknown }>()

const titleId = useId()
const dialogEl = useTemplateRef<HTMLDialogElement>('dialog')
const closeEl = useTemplateRef<HTMLButtonElement>('close')
defineExpose({ focusClose: () => closeEl.value?.focus() })
// Taken before the dialog takes focus. The browser doesn't always give focus back when the
// dialog is removed with v-if, so this does.
const returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null

onMounted(() => dialogEl.value?.showModal())
onBeforeUnmount(() => {
  // Closed first: while it is open the page behind it is inert, and focus() there does nothing.
  if (dialogEl.value?.open) dialogEl.value.close()
  if (returnTo?.isConnected) returnTo.focus()
})

// A click is on the backdrop when the dialog element itself is both pressed and released on.
// One pressed inside (an option of a drop-down list, which then closes, or a text selection
// dragged out) and released over the backdrop is not.
let pressedInside = false

function onPress(e: MouseEvent) {
  pressedInside = e.target !== dialogEl.value
}

function onBackdrop(e: MouseEvent) {
  const inside = pressedInside
  pressedInside = false
  if (e.target === dialogEl.value && !inside) emit('close')
}
</script>

<template>
  <dialog
    ref="dialog"
    class="m-auto max-h-[min(720px,90dvh)] w-[min(var(--w),calc(100vw-24px))] flex-col overflow-hidden rounded-xl border border-line bg-surface p-0 text-fg shadow-drawer open:flex backdrop:bg-scrim"
    :class="panes && 'h-[min(720px,90dvh)]'"
    :style="{ '--w': panes ? '880px' : wide ? '760px' : '480px' }"
    role="dialog"
    :aria-labelledby="titleId"
    @cancel.prevent="emit('close')"
    @mousedown="onPress"
    @click="onBackdrop"
  >
    <header class="flex items-center gap-2 border-b border-line py-3 pr-3 pl-5">
      <h2 :id="titleId" class="flex-1 text-[15px] font-semibold">{{ title }}</h2>
      <button
        ref="close"
        type="button"
        class="inline-grid size-[30px] place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg"
        :aria-label="texts.close"
        @click="emit('close')"
      >
        <Icon name="close" />
      </button>
    </header>
    <div
      class="min-h-0 flex-1"
      :class="panes ? 'flex max-md:flex-col' : 'scroll-thin overflow-y-auto px-5 py-4'"
    >
      <slot />
    </div>
    <footer
      v-if="$slots.footer"
      class="flex items-center justify-end gap-2 border-t border-line px-5 py-3"
    >
      <slot name="footer" />
    </footer>
  </dialog>
</template>
