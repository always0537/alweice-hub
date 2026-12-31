<script setup lang="ts">
import { useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { terminalNames, terminalOf } from '../../terminals'
import { texts } from '../../texts'
import { useRename } from '../../useRename'
import RenameField from '../ui/RenameField.vue'
import TerminalOptions from './TerminalOptions.vue'

const { machine, id } = defineProps<{ machine: MachineId; id: string }>()

const corner = useTemplateRef<HTMLElement>('corner')
const { editing, busy, error, start, save, cancel } = useRename(
  () => id,
  () => corner.value?.querySelector('button') ?? null,
  () => machine,
  () => terminalNames,
)
</script>

<template>
  <div
    ref="corner"
    class="absolute top-2 right-2 z-10 flex max-w-60 flex-col items-end gap-1 rounded-md bg-surface shadow-md"
    data-test="terminal-corner"
  >
    <RenameField
      v-if="editing"
      class="h-10 w-60 rounded-md border border-line-strong bg-surface px-2 text-fg focus:border-accent focus:outline-none"
      :value="terminalOf(machine, id)?.name ?? ''"
      :placeholder="texts.terminal"
      :busy="busy"
      @save="save"
      @cancel="cancel"
    />
    <TerminalOptions v-else :machine="machine" :id="id" @rename="start" />
    <p v-if="error" class="px-2 pb-1 text-[13px] break-words text-error" role="alert" data-test="terminal-rename-error">
      {{ error }}
    </p>
  </div>
</template>
