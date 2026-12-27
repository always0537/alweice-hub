<script setup lang="ts">
// A modal dialog on the native <dialog>: showModal() keeps the page behind it inert, Escape and a
// click on the backdrop close it, and focus goes back to where it was once it is gone.
import { onBeforeUnmount, onMounted, useId, useTemplateRef } from 'vue'
import { keyboardHeight } from '../../files/edit/editor'
import { texts } from '../../texts'
import Icon from './Icon.vue'

// `panes`: larger, always of the same size, and what is in it does its own scrolling (Settings).
// `bare`: as high as the window and without the title's row, for one of the panes on its own.
// `onEscape`: asked first when Escape is pressed; `true` when it did something with it, and the
// dialog then stays.
const {
  title,
  wide = false,
  panes = false,
  bare = false,
  onEscape,
} = defineProps<{
  title: string
  wide?: boolean
  panes?: boolean
  bare?: boolean
  onEscape?: () => boolean
}>()
const emit = defineEmits<{ close: [] }>()
defineSlots<{ default(): unknown; footer?(): unknown }>()

const titleId = useId()
const dialogEl = useTemplateRef<HTMLDialogElement>('dialog')
const closeEl = useTemplateRef<HTMLButtonElement>('close')
defineExpose({ focusClose: () => closeEl.value?.focus() })
// Taken before the dialog takes focus. The browser doesn't always give focus back when the
// dialog is removed with v-if, so this does.
const returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null

// A phone's keyboard covers the bottom of the page without making it smaller: the dialog then keeps
// to what is still seen, with its buttons above the keyboard.
const viewport = window.visualViewport

function followKeyboard() {
  const el = dialogEl.value
  if (!el || !viewport) return
  // From 1 px: at some zoom levels the two heights differ by a fraction of one.
  const isOpen =
    keyboardHeight(window.innerHeight, viewport) >= 1 && (viewport.scale ?? 1) <= 1
  const height = isOpen ? `${viewport.height}px` : ''
  Object.assign(el.style, {
    top: isOpen ? `${viewport.offsetTop}px` : '',
    bottom: isOpen ? 'auto' : '',
    marginTop: isOpen ? '0px' : '',
    marginBottom: isOpen ? '0px' : '',
    height: panes || bare ? height : '',
    maxHeight: height,
  })
}
// Before what is in the dialog listens, and without waiting for Vue: a list placed at its field
// (FolderField.vue) looks for it on the same event, and must find it where it ends up.
viewport?.addEventListener('resize', followKeyboard)
viewport?.addEventListener('scroll', followKeyboard)

onMounted(() => {
  dialogEl.value?.showModal()
  followKeyboard()
})
onBeforeUnmount(() => {
  viewport?.removeEventListener('resize', followKeyboard)
  viewport?.removeEventListener('scroll', followKeyboard)
  // Closed first: while it is open the page behind it is inert, and focus() there does nothing.
  if (dialogEl.value?.open) dialogEl.value.close()
  if (returnTo?.isConnected) returnTo.focus()
})

// Here and not on `cancel`: the browser lets only the first of two Escapes in a row be stopped
// there, and closes the dialog on the second.
function onKeydown(e: KeyboardEvent) {
  if (e.key !== 'Escape' || e.isComposing || e.defaultPrevented) return
  if (onEscape?.()) e.preventDefault()
}

// Asked here too: a phone's Back closes a dialog without a key.
function onCancel() {
  if (!onEscape?.()) emit('close')
}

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
    class="m-auto w-[min(var(--w),calc(100vw-24px))] flex-col overflow-hidden rounded-xl border border-line bg-surface p-0 text-fg shadow-drawer open:flex backdrop:bg-scrim"
    :class="
      bare ? 'h-dvh max-h-dvh' : ['max-h-[min(720px,90dvh)]', panes && 'h-[min(720px,90dvh)]']
    "
    :style="{ '--w': panes ? '880px' : wide ? '760px' : '480px' }"
    role="dialog"
    :aria-labelledby="bare ? undefined : titleId"
    :aria-label="bare ? title : undefined"
    @keydown="onKeydown"
    @cancel.prevent="onCancel"
    @mousedown="onPress"
    @click="onBackdrop"
  >
    <header v-if="!bare" class="flex items-center gap-2 border-b border-line py-3 pr-3 pl-5">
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
      :class="panes || bare ? 'flex max-md:flex-col' : 'scroll-thin overflow-y-auto px-5 py-4'"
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
