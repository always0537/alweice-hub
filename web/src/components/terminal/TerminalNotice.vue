<script setup lang="ts">
import Btn from '../ui/Btn.vue'

defineProps<{ text: string; action?: string; busy: boolean; error: string }>()
const emit = defineEmits<{ act: [] }>()
</script>

<template>
  <div
    class="absolute inset-x-3 bottom-3 z-10 mx-auto flex max-w-[640px] flex-col gap-2 rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-muted shadow-md"
    :aria-busy="busy"
    data-test="terminal-notice"
  >
    <div class="flex min-h-[30px] items-center justify-between gap-3">
      <span class="min-w-0" role="status">{{ text }}</span>
      <Btn
        v-if="action"
        variant="primary"
        size="sm"
        class="shrink-0"
        :disabled="busy"
        data-test="terminal-notice-action"
        @click="emit('act')"
      >
        {{ action }}
      </Btn>
    </div>
    <p v-if="error" class="text-[13px] break-words text-error" role="alert" data-test="terminal-notice-error">
      {{ error }}
    </p>
  </div>
</template>
