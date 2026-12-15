<script setup lang="ts">
// The notice of toast.ts, at the top middle of the page over what is there (it moves nothing).
// A live region: a screen reader says it, and focus stays where it is.
import { toastState } from '../../toast'
</script>

<template>
  <div
    role="status"
    class="pointer-events-none fixed inset-x-0 top-3 z-50 flex justify-center px-3"
    data-test="toast-region"
  >
    <p
      v-if="toastState.text"
      class="pointer-events-auto max-w-[min(480px,100%)] rounded-lg border border-line bg-surface px-4 py-2 text-[13px] whitespace-pre-line text-fg shadow-drawer"
      data-test="toast"
    >
      {{ toastState.text }}
    </p>
  </div>
</template>
