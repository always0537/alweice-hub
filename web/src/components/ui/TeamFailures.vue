<script setup lang="ts">
import type { TeamFailure } from '../../api'
import { texts } from '../../texts'

defineProps<{ failed: TeamFailure[]; say: (title: string, why: string) => string }>()
</script>

<template>
  <div role="alert" class="flex flex-col gap-1.5 text-[13px] break-words">
    <p v-for="(f, i) in failed" :key="i" class="text-error" data-test="team-problem">
      {{ say(f.title || texts.untitledConversation, f.message) }}
    </p>
    <p class="text-fg-2" data-test="try-again-text">{{ texts.tryAgainForRest }}</p>
  </div>
</template>
