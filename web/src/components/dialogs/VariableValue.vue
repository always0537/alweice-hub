<script setup lang="ts">
// A value as it is, line breaks too, or why it could not be shown.
import { texts } from '../../texts'
import type { AskedValue } from '../../variableView'

const { asked } = defineProps<{ asked: AskedValue }>()
</script>

<template>
  <p
    v-if="'value' in asked"
    class="min-h-7 rounded-md bg-sunken px-2 py-1 font-mono text-xs leading-5 wrap-anywhere whitespace-pre-wrap text-fg"
    data-test="variable-value"
    >{{ asked.value }}</p
  >
  <p v-else class="text-xs text-error" role="alert" data-test="variable-not-shown">
    {{ texts.variableNotShown(asked.error) }}
  </p>
</template>
