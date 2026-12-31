<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { type MachineId, reasonOf } from '../../api'
import { endTerminal, isTerminalGone } from '../../terminals'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

const { machine, id, programs } = defineProps<{
  machine: MachineId
  id: string
  name: string
  programs: string[]
}>()
const emit = defineEmits<{ close: [] }>()

const counted = computed(() => {
  const counts = new Map<string, number>()
  for (const program of programs) counts.set(program, (counts.get(program) ?? 0) + 1)
  return [...counts].map(([program, n]) => (n === 1 ? program : texts.programTimes(program, n)))
})

watch(
  () => isTerminalGone(machine, id),
  (gone) => {
    if (gone) emit('close')
  },
)

const isBusy = ref(false)
const error = ref('')

async function end(): Promise<void> {
  isBusy.value = true
  error.value = ''
  try {
    await endTerminal(machine, id, true)
    emit('close')
  } catch (e) {
    error.value = reasonOf(e)
  } finally {
    isBusy.value = false
  }
}
</script>

<template>
  <Modal :title="texts.terminalStillRunning(name)" data-test="end-terminal" @close="emit('close')">
    <p class="text-[13.5px]">{{ texts.endsPrograms }}</p>
    <ul class="mt-2 list-disc pl-5 font-mono text-[13px] break-words" data-test="end-terminal-programs">
      <li v-for="program in counted" :key="program">{{ program }}</li>
    </ul>
    <p v-if="error" class="mt-3 text-[13px] text-error" role="alert" data-test="end-terminal-error">
      {{ error }}
    </p>
    <template #footer>
      <Btn @click="emit('close')">{{ texts.cancel }}</Btn>
      <Btn variant="primary" :disabled="isBusy" data-test="end-terminal-yes" @click="end">
        {{ texts.endIt }}
      </Btn>
    </template>
  </Modal>
</template>
