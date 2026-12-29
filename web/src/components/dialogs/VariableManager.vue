<script setup lang="ts">
// The variables of one machine's agents (PRD-68), a row for each, and adding more.
import { computed, shallowRef, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import { texts } from '../../texts'
import { useShownValue, useVariableForms, type VariablesContext } from '../../variableView'
import { useVariables } from '../../variables'
import Btn from '../ui/Btn.vue'
import VariableForm from './VariableForm.vue'
import VariablePaste from './VariablePaste.vue'
import VariableRow from './VariableRow.vue'

const { machine } = defineProps<{ machine: MachineId }>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

const page = useVariables(machine)
const shown = useShownValue(machine, page.valueOf)
const forms = useVariableForms()
const context: VariablesContext = { page, shown, forms }

/** The agents the lines at the top are about. */
const told = shallowRef(page.agents)
watch([() => page.agents, () => forms.open], () => {
  // A line more or less would move the form away from who is typing in it.
  if (forms.open === null) told.value = page.agents
})
const onlyInHub = computed(() => told.value.filter((agent) => !agent.terminal))
const failed = computed(() => told.value.filter((agent) => agent.error !== null))

const rows = computed(() => {
  const { variables } = page
  const form = forms.open
  if (form?.kind !== 'value' || variables.some(({ name }) => name === form.name)) return variables
  // Someone else deleted it: the form stays where it was, and saving adds the variable again.
  const next = variables.findIndex(({ name }) => name > form.name)
  const at = next < 0 ? variables.length : next
  const gone = { name: form.name, shared: false, own: [] }
  return [...variables.slice(0, at), gone, ...variables.slice(at)]
})

// The form is in the row of its agent.
watch(
  () => {
    const form = forms.open
    if (form?.kind !== 'value' || form.agent === null) return false
    return !page.agents.some(({ id }) => id === form.agent)
  },
  (isGone) => {
    if (isGone) forms.close()
  },
)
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
      <p v-if="rows.length === 0" class="text-muted" data-test="no-variables">
        {{ texts.noVariables }}
      </p>
      <ul v-else class="flex flex-col divide-y divide-line">
        <VariableRow
          v-for="variable in rows"
          :key="variable.name"
          :variable="variable"
          :context="context"
        />
      </ul>
      <div class="flex flex-wrap gap-2">
        <Btn
          variant="primary"
          data-test="variable-add"
          @click="forms.show({ kind: 'add' }, $event)"
        >
          {{ texts.addVariable }}
        </Btn>
        <Btn data-test="variable-paste" @click="forms.show({ kind: 'paste' }, $event)">
          {{ texts.pasteVariables }}
        </Btn>
      </div>
      <VariableForm v-if="forms.open?.kind === 'add'" :context="context" @close="forms.close()" />
      <VariablePaste v-if="forms.open?.kind === 'paste'" :context="context" @close="forms.close()" />
    </template>
  </div>
</template>
