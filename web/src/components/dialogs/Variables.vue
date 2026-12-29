<script setup lang="ts">
// Variables of Settings (PRD-68): the environment variables the agents of a machine get. Which machine
// is `ui.machine`; the picker stays while the rest is mounted anew for each machine. A machine that
// cannot be asked says why instead, and is read once it can be.
import { computed } from 'vue'
import { insteadOfAgents } from '../../pluginView'
import { ui } from '../../ui'
import MachinePicker from './MachinePicker.vue'
import VariableManager from './VariableManager.vue'

const notice = computed(() => insteadOfAgents(ui.machine))
</script>

<template>
  <div class="flex flex-col gap-3">
    <MachinePicker id="variables-machine" />
    <p
      v-if="notice !== null"
      class="text-[13px] break-words text-muted"
      role="status"
      data-test="variables-notice"
    >
      {{ notice }}
    </p>
    <VariableManager v-else :key="ui.machine" :machine="ui.machine" />
  </div>
</template>
