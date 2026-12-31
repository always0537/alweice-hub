<script setup lang="ts">
import type { MachineId } from '../../api'
import TerminalPanel from './TerminalPanel.vue'

defineProps<{ machine: MachineId; id: string }>()
</script>

<template>
  <div class="relative flex min-h-0 min-w-0 flex-1 flex-col" data-test="terminal-tab">
    <TerminalPanel :machine="machine" :id="id" />
  </div>
</template>
