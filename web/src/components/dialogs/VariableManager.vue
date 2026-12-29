<script setup lang="ts">
// The variables of one machine's agents (PRD-68), a row for each.
import { computed, useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import { texts } from '../../texts'
import { useShownValue, type VariablesContext } from '../../variableView'
import { useVariables } from '../../variables'
import Btn from '../ui/Btn.vue'
import VariableRow from './VariableRow.vue'

const { machine } = defineProps<{ machine: MachineId }>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

const page = useVariables(machine)
const shown = useShownValue(machine, page.valueOf)
const context: VariablesContext = { page, shown }

const onlyInHub = computed(() => page.agents.filter((agent) => !agent.terminal))
const failed = computed(() => page.agents.filter((agent) => agent.error !== null))
</script>

<template>
  <div
    ref="root"
    tabindex="-1"
    class="flex min-w-0 flex-col gap-3 text-[13px] wrap-anywhere outline-none"
    data-test="variable-manager"
  >
    <div class="flex flex-col gap-1 text-xs text-muted">
      <p>{{ texts.aboutVariables }}</p>
      <p v-for="agent in onlyInHub" :key="agent.id" data-test="variables-only-in-hub">
        {{ texts.variablesOnlyInHub(agent.name) }}
      </p>
    </div>
    <p
      v-for="agent in failed"
      :key="agent.id"
      class="text-xs whitespace-pre-line text-error"
      role="alert"
      data-test="variables-agent-error"
    >
      {{ texts.variablesNotUpdated(agent.name, agent.error!) }}
    </p>

    <p v-if="page.loading" class="text-muted" data-test="variables-loading">{{ texts.loading }}</p>
    <div v-else-if="page.loadError !== null" class="flex flex-col items-start gap-2" role="alert">
      <p class="text-error" data-test="variables-error">
        {{ texts.variablesUnreadable(page.loadError) }}
      </p>
      <Btn size="sm" data-test="variables-retry" @click="page.retry()">{{ texts.tryAgain }}</Btn>
    </div>
    <template v-else>
      <p v-if="page.variables.length === 0" class="text-muted" data-test="no-variables">
        {{ texts.noVariables }}
      </p>
      <ul v-else class="flex flex-col divide-y divide-line">
        <VariableRow
          v-for="variable in page.variables"
          :key="variable.name"
          :variable="variable"
          :context="context"
        />
      </ul>
    </template>
  </div>
</template>
