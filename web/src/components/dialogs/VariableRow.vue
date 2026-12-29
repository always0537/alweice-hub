<script setup lang="ts">
// A variable: its shared value, and under it, once it is opened, what each agent has of it.
import { computed, ref, useId, useTemplateRef } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import { waitingButton } from '../../pluginView'
import { texts } from '../../texts'
import { useRemoval, type VariablesContext } from '../../variableView'
import type { Variable } from '../../variables'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import VariableAgentRow from './VariableAgentRow.vue'
import VariableDelete from './VariableDelete.vue'
import VariableForm from './VariableForm.vue'
import VariableValue from './VariableValue.vue'

const { variable, context } = defineProps<{ variable: Variable; context: VariablesContext }>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const id = useId()
const isOpen = ref(false)
function toggle() {
  isOpen.value = !isOpen.value
  // A form that is not seen would still hold back the lines at the top of the page.
  const form = context.forms.open
  if (!isOpen.value && form?.kind === 'value' && form.name === variable.name && form.agent !== null) {
    context.forms.close()
  }
}
const owners = computed(() =>
  context.page.agents.filter((agent) => variable.own.includes(agent.id)).map(({ name }) => name),
)

const asked = computed(() => context.shown.of(variable.name, null))
const isShown = computed(() => asked.value !== null && 'value' in asked.value)
const showText = computed(() => (isShown.value ? texts.hideVariable : texts.showVariable))

const {
  state: removal,
  ask,
  stopAsking,
  remove,
} = useRemoval(context, () => ({ name: variable.name, agent: null }))
/** The agents whose settings have it. */
const inSettings = computed(() =>
  context.page.agents
    .filter(({ id, terminal }) => terminal && (variable.shared || variable.own.includes(id)))
    .map(({ name }) => name),
)
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex min-w-0 flex-col gap-2 py-2.5 outline-none first:pt-0"
    :aria-label="variable.name"
    data-test="variable"
  >
    <div class="flex flex-wrap items-start gap-x-3 gap-y-1.5">
      <div class="min-w-32 flex-1">
        <button
          type="button"
          class="flex max-w-full items-start gap-1 rounded text-left font-mono text-[13px] font-medium hover:text-accent"
          :aria-expanded="isOpen"
          :aria-controls="isOpen ? id : undefined"
          data-test="variable-name"
          @click="toggle"
        >
          <Icon
            name="chevron"
            :size="13"
            class="mt-[3px] shrink-0 text-muted transition-transform duration-150 motion-reduce:transition-none"
            :class="isOpen ? 'rotate-90' : ''"
          />
          <span class="min-w-0">{{ variable.name }}</span>
        </button>
        <p class="text-xs text-muted" data-test="variable-shared">
          <template v-if="!variable.shared">{{ texts.noSharedVariable }}</template>
          <template v-else>
            {{ texts.sharedVariable }}
            <template v-if="!isShown">{{ texts.hiddenVariable }}</template>
          </template>
        </p>
        <p v-if="owners.length > 0" class="text-xs text-muted" data-test="variable-owners">
          {{ texts.variableOwnedBy(owners) }}
        </p>
      </div>
      <div class="flex flex-wrap gap-1.5">
        <Btn
          v-if="variable.shared"
          size="sm"
          variant="quiet"
          :aria-label="texts.variableAction(showText, variable.name)"
          data-test="variable-show"
          @click="context.shown.toggle(variable.name, null)"
        >
          {{ showText }}
        </Btn>
        <Btn
          size="sm"
          variant="quiet"
          :aria-label="texts.variableAction(texts.editVariable, variable.name)"
          data-test="variable-edit"
          @click="context.forms.show({ kind: 'value', name: variable.name, agent: null }, $event)"
        >
          {{ texts.editVariable }}
        </Btn>
        <Btn
          size="sm"
          variant="quiet"
          :class="waitingButton"
          :aria-label="texts.variableAction(texts.deleteVariable, variable.name)"
          :aria-disabled="context.page.busy || undefined"
          data-test="variable-delete"
          @click="ask"
        >
          {{ texts.deleteVariable }}
        </Btn>
      </div>
    </div>
    <VariableValue v-if="asked" :asked="asked" />
    <VariableDelete
      v-if="removal.asking"
      :text="texts.deleteVariableConfirm(variable.name, inSettings)"
      :busy="context.page.busy"
      @cancel="stopAsking"
      @confirm="remove"
    />
    <p
      v-if="removal.error"
      class="text-xs whitespace-pre-line text-error"
      role="alert"
      data-test="variable-delete-error"
    >
      {{ removal.error }}
    </p>
    <VariableForm
      v-if="context.forms.isOf(variable.name, null)"
      :context="context"
      :of="{ name: variable.name, agent: null }"
      @close="context.forms.close()"
    />
    <ul
      v-if="isOpen"
      :id="id"
      class="flex flex-col divide-y divide-line border-l border-line pl-3"
      data-test="variable-agents"
    >
      <VariableAgentRow
        v-for="agent in context.page.agents"
        :key="agent.id"
        :variable="variable"
        :agent="agent"
        :context="context"
      />
    </ul>
  </li>
</template>
