<script setup lang="ts">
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
