<script setup lang="ts">
// A modal dialog: focus moves into it when it opens, Tab stays inside, Escape closes it, and
// focus returns to where it was when it closes. Keys are watched on the whole document, so they
// work even when focus has dropped out of the dialog.
import { nextTick, onBeforeUnmount, onMounted, ref } from 'vue'

defineProps<{ labelledby: string }>()
const emit = defineEmits<{ close: [] }>()

const panel = ref<HTMLElement>()
let returnTo: HTMLElement | null = null

const FOCUSABLE =
  'button:not([disabled]), input:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'

function focusables(): HTMLElement[] {
  return Array.from(panel.value?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? [])
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    if (e.defaultPrevented) return
    e.preventDefault()
    emit('close')
    return
  }
  if (e.key !== 'Tab') return
  const items = focusables()
  if (items.length === 0) return
  const first = items[0]!
  const last = items[items.length - 1]!
  const inside = panel.value?.contains(document.activeElement) ?? false
  if (!inside) {
    e.preventDefault()
    first.focus()
  } else if (e.shiftKey && document.activeElement === first) {
    e.preventDefault()
    last.focus()
  } else if (!e.shiftKey && document.activeElement === last) {
    e.preventDefault()
    first.focus()
  }
}

onMounted(async () => {
  returnTo = document.activeElement as HTMLElement | null
  document.addEventListener('keydown', onKeydown)
  await nextTick()
  focusables()[0]?.focus()
})

onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKeydown)
  returnTo?.focus()
})
</script>

<template>
  <div class="fixed inset-0 z-10 flex items-center justify-center bg-slate-900/40 p-4">
    <div
      ref="panel"
      role="dialog"
      aria-modal="true"
      :aria-labelledby="labelledby"
      class="w-full max-w-md rounded-lg bg-white p-6 shadow-xl"
    >
      <slot />
    </div>
  </div>
</template>
