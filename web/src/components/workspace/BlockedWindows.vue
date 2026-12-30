<script setup lang="ts">
import { texts } from '../../texts'
import { blockedWindows } from '../../windows/restore'
</script>

<template>
  <p
    v-if="blockedWindows > 0"
    role="status"
    class="shrink-0 border-b border-waiting-border bg-waiting-tint px-4 py-1.5 text-center text-[13px] text-waiting-ink"
    data-test="blocked-windows"
  >
    {{ texts.windowsBlocked(blockedWindows) }}
  </p>
</template>
