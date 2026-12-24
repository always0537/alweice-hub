<script setup lang="ts">
// A prompt the agent has not read yet: the user's words as typed, marked Queued, or, when the agent
// reads it only with the next message (`deferred`, PRD-49), with a line saying so. A
// queued Hub command, which waits for the turn before it to end (PRD-21) shows as its command list entry says: its label, followed by its
// arguments when it has any (`Compact`, `Compact: keep x`), with a button that takes it off the
// queue when it can be cancelled. `spec` is that entry; `null` (a prompt, or a command the list
// does not have) shows the text as typed. The label and the noun are the core's English data, not
// in `texts.ts` (ADR-21-1).
import { computed } from 'vue'
import type { CommandSpec } from '../../api'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const props = defineProps<{
  text: string
  spec: CommandSpec | null
  agentName: string
  deferred?: boolean
}>()
const emit = defineEmits<{ cancel: [] }>()

const shown = computed(() => {
  const spec = props.spec
  if (!spec) return props.text
  const head = `/${spec.name}`
  const args = (props.text.startsWith(head) ? props.text.slice(head.length) : '').trim()
  return args === '' ? spec.label : texts.queuedCommand(spec.label, args)
})
const cancelLabel = computed(() => (props.spec ? texts.cancelQueued(props.spec.noun) : ''))
</script>

<template>
  <li data-item="queued" data-test="item" class="flex min-w-0 flex-col">
    <div class="my-1 flex max-w-[80%] flex-col items-end gap-1 self-end part-narrow:max-w-[92%]">
      <div class="flex min-w-0 items-center gap-1.5">
        <!-- No whitespace around the text: pre-wrap would show it -->
        <p
          class="min-w-0 rounded-xl border border-dashed border-line-strong bg-surface px-3.5 py-2.5 text-[14px] leading-[1.6] break-words whitespace-pre-wrap text-fg-2"
          data-test="item-text"
        >{{ shown }}</p>
        <button
          v-if="spec?.cancellable"
          type="button"
          class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg"
          :aria-label="cancelLabel"
          :data-tip="cancelLabel"
          data-test="cancel-queued"
          @click="emit('cancel')"
        >
          <Icon name="close" :size="14" />
        </button>
      </div>
      <span v-if="deferred" class="text-[12px] text-faint" data-test="deferred">{{
        texts.readWithNext(agentName)
      }}</span>
      <span v-else class="text-[12px] text-faint" data-test="queued">{{ texts.queued }}</span>
    </div>
  </li>
</template>
