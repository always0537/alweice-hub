<script setup lang="ts">
// What one agent has of a variable: the shared value, one of its own, or none.
import { computed, useTemplateRef } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import { texts } from '../../texts'
import type { VariablesContext } from '../../variableView'
import type { Variable, VariableAgent } from '../../variables'
import Btn from '../ui/Btn.vue'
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
const labelOf = (action: string) => texts.variableAction(action, variable.name, agent.name)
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
      </div>
    </div>
    <VariableValue v-if="asked" :asked="asked" />
  </li>
</template>
