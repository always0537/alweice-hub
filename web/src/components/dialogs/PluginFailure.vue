<script setup lang="ts">
// Why something about plugins failed, with Try again when `retry` is given. The words can come
// from Git or an agent: plain text, however long.
import { waitingButton } from '../../pluginView'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const { detail = null, busy = false } = defineProps<{
  text: string
  detail?: string | null
  busy?: boolean
  retry?: () => void
}>()
</script>

<template>
  <div class="flex min-w-0 flex-col items-start gap-1.5" role="alert" data-test="plugin-failure">
    <p class="max-w-full text-xs break-words whitespace-pre-line text-error">{{ text }}</p>
    <p
      v-if="detail"
      class="max-w-full font-mono text-xs break-words whitespace-pre-line text-fg-2"
      data-test="plugin-failure-detail"
    >
      {{ detail }}
    </p>
    <Btn
      v-if="retry"
      size="sm"
      :class="waitingButton"
      :aria-disabled="busy || undefined"
      data-test="plugin-try-again"
      @click="retry()"
    >
      {{ texts.tryAgain }}
    </Btn>
  </div>
</template>
