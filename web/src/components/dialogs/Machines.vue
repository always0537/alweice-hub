<script setup lang="ts">
// The machines dialog (PRD-33): the other machines the Hub manages, in the order they were added,
// each with how the core's connection to it is, why it is offline and what its user may want to
// fix. This machine is not on it: its name cannot be changed (PRD-33 acceptance 17). The list is
// machinesState, which the `machine.*` events keep current.
import { computed } from 'vue'
import type { MachineView } from '../../api'
import { machineOf, machinesState } from '../../machines'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

const emit = defineEmits<{ close: [] }>()

const machines = computed(() =>
  machinesState.order.map(machineOf).filter((m): m is MachineView => m !== null),
)

const reasonOf = (m: MachineView) => (m.reason === null ? undefined : texts.machineReason[m.reason])
</script>

<template>
  <Modal :title="texts.machines" @close="emit('close')">
    <div class="flex flex-col gap-3">
      <p v-if="machines.length === 0" class="text-[13px] text-muted" data-test="machines-empty">
        {{ texts.noMachines }}
      </p>
      <ul v-else class="divide-y divide-line rounded-lg border border-line">
        <li
          v-for="m in machines"
          :key="m.id"
          class="flex flex-col gap-2 px-3.5 py-2.5"
          data-test="machine"
          :data-id="m.id"
        >
          <div class="min-w-0">
            <p class="truncate text-[14px] font-medium" data-test="machine-name">{{ m.name }}</p>
            <p class="flex flex-wrap items-center gap-x-1 text-xs text-muted">
              <span data-test="machine-state">{{ texts.machineState[m.state] }}</span>
              <template v-if="m.state === 'offline' && reasonOf(m)">
                <span aria-hidden="true">·</span>
                <span data-test="machine-reason">{{ reasonOf(m) }}</span>
              </template>
              <span aria-hidden="true">·</span>
              <span data-test="machine-target">{{ m.target }}</span>
              <span aria-hidden="true">·</span>
              <span data-test="machine-os">{{ texts.machineOs[m.os] }}</span>
            </p>
          </div>
          <p
            v-for="(w, i) in m.warnings"
            :key="i"
            class="text-xs text-fg-2"
            data-test="machine-warning"
          >
            {{ texts.machineWarning(w) }}
          </p>
        </li>
      </ul>
      <Btn class="self-start" data-test="machine-add">{{ texts.addMachine }}</Btn>
    </div>
  </Modal>
</template>
