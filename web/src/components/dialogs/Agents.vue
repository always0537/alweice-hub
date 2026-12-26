<script setup lang="ts">
// Agents of Settings (PRD-62): the agents of the machine picked here (`ui.machine`). A machine that
// cannot be asked says why instead, and is asked once it can be. One that stops answering only
// hides its agents: what was typed and the steps of a sign-in are there again after.
import { computed, ref, watch } from 'vue'
import type { MachineId } from '../../api'
import { insteadOfAgents } from '../../pluginView'
import { ui } from '../../ui'
import AgentSettings from './AgentSettings.vue'
import MachinePicker from './MachinePicker.vue'

const notice = computed(() => insteadOfAgents(ui.machine))

/** The machine picked, once it could be asked since it was picked. */
const mounted = ref<MachineId | null>(null)
watch(
  [() => ui.machine, notice],
  ([m, why]) => {
    if (why === null) mounted.value = m
    else if (mounted.value !== m) mounted.value = null
  },
  { immediate: true },
)
</script>

<template>
  <div class="flex flex-col gap-3">
    <MachinePicker id="agents-machine" />
    <p
      v-if="notice !== null"
      class="text-[13px] break-words text-muted"
      role="status"
      data-test="agents-notice"
    >
      {{ notice }}
    </p>
    <AgentSettings
      v-if="mounted === ui.machine"
      :key="ui.machine"
      :machine="ui.machine"
      :is-hidden="notice !== null"
    />
  </div>
</template>
