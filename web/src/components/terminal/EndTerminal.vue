<script setup lang="ts">
import { ref } from 'vue'
import { type MachineId, reasonOf } from '../../api'
import { endTerminal } from '../../terminals'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

const { machine, id } = defineProps<{
  machine: MachineId
  id: string
  name: string
  programs: string[]
}>()
const emit = defineEmits<{ close: [] }>()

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
      <li v-for="(program, i) in programs" :key="i">{{ program }}</li>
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
