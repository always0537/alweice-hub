<script setup lang="ts">
// Setting one value: of a variable to be named here, or of the one `of` names, whose value now is
// neither asked for nor shown. The value can be read while it is typed, and is kept nowhere else.
import { computed, onMounted, ref, useId, useTemplateRef, watch } from 'vue'
import { waitingButton } from '../../pluginView'
import { texts } from '../../texts'
import type { VariablesContext } from '../../variableView'
import Btn from '../ui/Btn.vue'
import Select, { type SelectOption } from '../ui/Select.vue'

const { context, of = null } = defineProps<{
  context: VariablesContext
  /** `agent`: `null` is the shared value. */
  of?: { name: string; agent: string | null } | null
}>()
const emit = defineEmits<{ close: [] }>()

/** No agent has an empty id. */
const ALL = ''

const id = useId()
const typedName = ref('')
const pickedAgent = ref(ALL)
const typedValue = ref('')
const error = ref<string | null>(null)

const name = computed(() => of?.name ?? typedName.value.trim())
// A token copied with the line break after it is still only the token.
const value = computed(() => typedValue.value.replace(/^([^\n]*)\n+$/, '$1'))
const agent = computed(() => (of ? of.agent : pickedAgent.value === ALL ? null : pickedAgent.value))
const agentName = computed(
  () => context.page.agents.find((one) => one.id === agent.value)?.name ?? null,
)
const options = computed<SelectOption[]>(() => [
  { id: ALL, label: texts.allAgents },
  ...context.page.agents.map(({ id, name }) => ({ id, label: name })),
])

const label = computed(() => {
  if (!of) return texts.variableValue
  return agentName.value === null
    ? texts.newSharedVariable(of.name)
    : texts.newOwnVariable(of.name, agentName.value)
})
const replaces = computed(() => {
  const old = of ? undefined : context.page.variables.find((one) => one.name === name.value)
  if (!old) return null
  if (agent.value === null) return old.shared ? texts.replacesShared([old.name]) : null
  return old.own.includes(agent.value) && agentName.value !== null
    ? texts.replacesOwn(old.name, agentName.value)
    : null
})

/** The agent picked can be gone by now. */
const canSave = computed(
  () => name.value !== '' && (agent.value === null || agentName.value !== null),
)

const formEl = useTemplateRef<HTMLFormElement>('form')
const firstEl = useTemplateRef<HTMLInputElement>('first')
const valueEl = useTemplateRef<HTMLTextAreaElement>('value')
function focus() {
  formEl.value?.scrollIntoView({ block: 'nearest' })
  ;(firstEl.value ?? valueEl.value)?.focus()
}
onMounted(focus)
// Asked for again while it is open.
watch(() => context.forms.open, focus, { flush: 'post' })

async function save() {
  if (!canSave.value || context.page.busy) return
  error.value = null
  const item = { name: name.value, agent: agent.value, value: value.value }
  const why = await context.page.set([item])
  if (why !== null) {
    error.value = why
    return
  }
  context.shown.hide()
  // What was typed since then is not saved.
  const isSaved =
    item.name === name.value && item.agent === agent.value && item.value === value.value
  if (isSaved) emit('close')
}
</script>

<template>
  <form
    ref="form"
    class="flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-surface px-3 py-2.5"
    data-test="variable-form"
    @submit.prevent="save"
  >
    <div v-if="!of" class="flex flex-col gap-1">
      <label :for="`${id}-name`" class="text-xs text-muted">{{ texts.variableName }}</label>
      <input
        :id="`${id}-name`"
        ref="first"
        v-model="typedName"
        class="h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 font-mono text-[13px] text-fg focus:border-accent focus:outline-none"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        data-test="variable-form-name"
      />
    </div>
    <div class="flex flex-col gap-1">
      <label :for="`${id}-value`" class="text-xs text-muted" data-test="variable-form-label">
        {{ label }}
      </label>
      <textarea
        :id="`${id}-value`"
        ref="value"
        v-model="typedValue"
        rows="3"
        class="scroll-thin w-full min-w-0 resize-y rounded-lg border border-line bg-bg px-2.5 py-1.5 font-mono text-[13px] text-fg focus:border-accent focus:outline-none"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        data-test="variable-form-value"
      />
    </div>
    <div v-if="!of" class="flex flex-col gap-1" data-test="variable-form-agent">
      <span :id="`${id}-agent-label`" class="text-xs text-muted">{{ texts.variableFor }}</span>
      <Select
        :id="`${id}-agent`"
        v-model="pickedAgent"
        :labelledby="`${id}-agent-label`"
        :options="options"
      />
    </div>
    <p v-if="replaces" class="text-xs text-fg-2" role="status" data-test="variable-form-replaces">
      {{ replaces }}
    </p>
    <p
      v-if="error"
      class="text-xs whitespace-pre-line text-error"
      role="alert"
      data-test="variable-form-error"
    >
      {{ error }}
    </p>
    <div class="flex justify-end gap-2">
      <Btn size="sm" variant="quiet" data-test="variable-form-cancel" @click="emit('close')">
        {{ texts.cancel }}
      </Btn>
      <Btn
        size="sm"
        variant="primary"
        type="submit"
        :class="waitingButton"
        :disabled="!canSave"
        :aria-disabled="context.page.busy || undefined"
        data-test="variable-form-save"
      >
        {{ texts.save }}
      </Btn>
    </div>
  </form>
</template>
