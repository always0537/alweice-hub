<script setup lang="ts">
// Setting many shared values at once, a `NAME=value` on each line. What can be saved is; the lines
// that cannot stay, to be put right.
import { computed, onMounted, ref, useId, useTemplateRef, watch } from 'vue'
import { waitingButton } from '../../pluginView'
import { texts } from '../../texts'
import type { VariablesContext } from '../../variableView'
import { linesOf, readLines } from '../../variables'
import Btn from '../ui/Btn.vue'

const { context } = defineProps<{ context: VariablesContext }>()
const emit = defineEmits<{ close: [] }>()

const id = useId()
const text = ref('')
const error = ref<string | null>(null)

const read = computed(() => readLines(text.value))
const replaced = computed(() => {
  const old = new Set(context.page.variables.filter((one) => one.shared).map(({ name }) => name))
  return read.value.items.map(({ name }) => name).filter((name) => old.has(name))
})

const formEl = useTemplateRef<HTMLFormElement>('form')
const textEl = useTemplateRef<HTMLTextAreaElement>('text')
function focus() {
  formEl.value?.scrollIntoView({ block: 'nearest' })
  textEl.value?.focus()
}
onMounted(focus)
// Asked for again while it is open.
watch(() => context.forms.open, focus, { flush: 'post' })

async function save() {
  const sent = text.value
  const { items, problems } = read.value
  if (items.length === 0 || context.page.busy) return
  error.value = null
  const why = await context.page.set(items.map((item) => ({ ...item, agent: null })))
  if (why !== null) {
    error.value = why
    return
  }
  context.shown.hide()
  // What was typed since then is not saved.
  if (text.value !== sent) return
  if (problems.length === 0) {
    emit('close')
    return
  }
  const lines = linesOf(sent)
  text.value = problems.map(({ line }) => lines[line - 1]).join('\n')
  textEl.value?.focus()
}
</script>

<template>
  <form
    ref="form"
    class="flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-surface px-3 py-2.5"
    data-test="variable-paste-form"
    @submit.prevent="save"
  >
    <div class="flex flex-col gap-1">
      <label :for="id" class="text-xs text-muted">{{ texts.variableLines }}</label>
      <textarea
        :id="id"
        ref="text"
        v-model="text"
        rows="6"
        class="scroll-thin w-full min-w-0 resize-y rounded-lg border border-line bg-bg px-2.5 py-1.5 font-mono text-[13px] text-fg focus:border-accent focus:outline-none"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        :aria-describedby="`${id}-hint`"
        data-test="variable-paste-text"
      />
      <p :id="`${id}-hint`" class="text-xs text-muted">{{ texts.variableLinesShared }}</p>
    </div>
    <ul v-if="read.problems.length > 0" class="flex flex-col gap-0.5 text-xs text-error">
      <li v-for="{ line, reason } in read.problems" :key="line" data-test="variable-paste-problem">
        {{ texts.badVariableLine(line, reason) }}
      </li>
    </ul>
    <p
      v-if="replaced.length > 0"
      class="text-xs text-fg-2"
      role="status"
      data-test="variable-paste-replaces"
    >
      {{ texts.replacesShared(replaced) }}
    </p>
    <p v-if="error" class="text-xs text-error" role="alert" data-test="variable-paste-error">
      {{ error }}
    </p>
    <div class="flex justify-end gap-2">
      <Btn size="sm" variant="quiet" data-test="variable-paste-cancel" @click="emit('close')">
        {{ texts.cancel }}
      </Btn>
      <Btn
        size="sm"
        variant="primary"
        type="submit"
        :class="waitingButton"
        :disabled="read.items.length === 0"
        :aria-disabled="context.page.busy || undefined"
        data-test="variable-paste-save"
      >
        {{ texts.save }}
      </Btn>
    </div>
  </form>
</template>
