<script setup lang="ts">
// What one agent has of a variable: the shared value, one of its own, or none.
import { computed, useTemplateRef, watch } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import { waitingButton } from '../../pluginView'
import { texts } from '../../texts'
import { useRemoval, type VariablesContext } from '../../variableView'
import type { Variable, VariableAgent } from '../../variables'
import Btn from '../ui/Btn.vue'
import VariableDelete from './VariableDelete.vue'
import VariableForm from './VariableForm.vue'
import VariableValue from './VariableValue.vue'

const { variable, agent, context } = defineProps<{
  variable: Variable
  agent: VariableAgent
  context: VariablesContext
}>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const isOwn = computed(() => variable.own.includes(agent.id))
const asked = computed(() => context.shown.of(variable.name, agent.id))
const isShown = computed(() => asked.value !== null && 'value' in asked.value)
const showText = computed(() => (isShown.value ? texts.hideVariable : texts.showVariable))
const editText = computed(() => (isOwn.value ? texts.editVariable : texts.setOwnVariable))
const labelOf = (action: string) => texts.variableAction(action, variable.name, agent.name)

const {
  state: removal,
  ask,
  stopAsking,
  remove,
} = useRemoval(context, () => ({ name: variable.name, agent: agent.id }))
const removeText = computed(() =>
  variable.shared ? texts.useSharedVariable : texts.deleteVariable,
)
// What was asked is not so any more: someone else deleted the value, or there is a shared one now.
watch(
  () => isOwn.value && !variable.shared,
  (canAsk) => {
    if (!canAsk) removal.asking = false
  },
)
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex min-w-0 flex-col gap-2 py-2 outline-none"
    :aria-label="agent.name"
    data-test="variable-agent"
  >
    <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5">
      <div class="min-w-32 flex-1">
        <p data-test="variable-agent-name">{{ agent.name }}</p>
        <p class="text-xs text-muted" data-test="variable-agent-has">
          <template v-if="isOwn">
            {{ texts.ownVariable }}
            <template v-if="!isShown">{{ texts.hiddenVariable }}</template>
          </template>
          <template v-else>
            {{ variable.shared ? texts.sharedVariable : texts.variableNotSet }}
          </template>
        </p>
      </div>
      <div class="flex flex-wrap gap-1.5">
        <Btn
          v-if="isOwn"
          size="sm"
          variant="quiet"
          :aria-label="labelOf(showText)"
          data-test="variable-show"
          @click="context.shown.toggle(variable.name, agent.id)"
        >
          {{ showText }}
        </Btn>
        <!-- One button for both words: it still has the focus once the agent has a value. -->
        <Btn
          size="sm"
          variant="quiet"
          :aria-label="labelOf(editText)"
          data-test="variable-edit"
          @click="
            context.forms.show({ kind: 'value', name: variable.name, agent: agent.id }, $event)
          "
        >
          {{ editText }}
        </Btn>
        <Btn
          v-if="isOwn"
          size="sm"
          variant="quiet"
          :class="waitingButton"
          :aria-label="labelOf(removeText)"
          :aria-disabled="context.page.busy || undefined"
          data-test="variable-remove-own"
          @click="variable.shared ? remove() : ask($event)"
        >
          {{ removeText }}
        </Btn>
      </div>
    </div>
    <VariableValue v-if="asked" :asked="asked" />
    <VariableDelete
      v-if="removal.asking"
      :text="texts.deleteOwnVariableConfirm(variable.name, agent.name, agent.terminal)"
      :busy="context.page.busy"
      @cancel="stopAsking"
      @confirm="remove"
    />
    <p
      v-if="removal.error && isOwn"
      class="text-xs whitespace-pre-line text-error"
      role="alert"
      data-test="variable-delete-error"
    >
      {{ removal.error }}
    </p>
    <VariableForm
      v-if="context.forms.isOf(variable.name, agent.id)"
      :context="context"
      :of="{ name: variable.name, agent: agent.id }"
      @close="context.forms.close()"
    />
  </li>
</template>
