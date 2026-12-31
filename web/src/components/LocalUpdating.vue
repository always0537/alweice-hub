<script setup lang="ts">
import { onBeforeUnmount, onMounted, useId, useTemplateRef } from 'vue'
import { useCountedModal } from '../modals'
import { texts } from '../texts'

useCountedModal()
const textId = useId()
const dialogEl = useTemplateRef<HTMLDialogElement>('dialog')
let returnTo: HTMLElement | null = null

onMounted(() => {
  returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null
  dialogEl.value?.showModal()
  // showModal() focuses the dialog itself (it has nothing to focus inside) in a browser; said
  // here too, as not every stand-in for it does.
  dialogEl.value?.focus()
})
onBeforeUnmount(() => {
  if (returnTo?.isConnected) returnTo.focus()
})
</script>

<template>
  <dialog
    ref="dialog"
    tabindex="-1"
    class="m-0 h-dvh max-h-none w-screen max-w-none place-items-center border-0 bg-bg p-6 text-fg outline-none open:grid backdrop:bg-scrim"
    :aria-labelledby="textId"
    data-test="local-updating"
    @cancel.prevent
  >
    <p :id="textId" role="status" class="max-w-md text-center text-[14px]" data-test="local-updating-text">
      {{ texts.localUpdating }}
    </p>
  </dialog>
</template>
