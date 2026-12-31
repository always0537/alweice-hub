<script setup lang="ts">
import type { MachineId } from '../../api'
import { texts } from '../../texts'

defineProps<{ machine: MachineId; id: string }>()
</script>

<template>
  <p class="p-6 text-[13.5px] text-muted" data-test="terminal-tab">{{ texts.loading }}</p>
</template>
