<script setup lang="ts">
// A prompt the agent has not read yet: the user's words as typed, under the pictures
// and the names of the files sent with them, marked Queued, or, when the agent
// reads it only with the next message (`deferred`, PRD-49), with a line saying so. `canSendNow` puts
// Send now beside the mark, which makes the agent read it at once; why that failed goes below.
// `focus-send-now` tells that the button took the focus, and with `null` that the user took it away
// (not that the button was disabled, which some browsers take the focus away for too).
// A queued Hub command (PRD-21), which waits for the turn before it to end, shows as its command
// list entry says: its label, followed by its
// arguments when it has any (`Compact`, `Compact: keep x`), with a button that takes it off the
// queue when it can be cancelled (not with `viewOnly`, in another Hub's conversation). `spec` is
// that entry; `null` (a prompt, or a command the list does not have) shows the text as typed. The label and the noun are the core's English data, not
// in `texts.ts` (ADR-21-1).
import { computed } from 'vue'
import type { CommandSpec, Mail } from '../../api'
import { splitFiles } from '../../messageFiles'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import MailSource from './MailSource.vue'
import SentFiles from './SentFiles.vue'
import SentPictures from './SentPictures.vue'

const props = defineProps<{
  text: string
  /** The ids of the pictures sent with it (PRD-51). */
  pictures?: string[]
  /** Only when another session sent it (PRD-57): shown on the other side, under its source. */
  mail?: Mail
  spec: CommandSpec | null
  agentName: string
  deferred?: boolean
  canSendNow?: boolean
  sendingNow?: boolean
  sendNowError?: string
  viewOnly?: boolean
}>()
const emit = defineEmits<{
  cancel: []
  sendNow: []
  focusSendNow: [button: HTMLButtonElement | null]
}>()

function onBlur(e: FocusEvent) {
  const button = e.currentTarget as HTMLButtonElement
  // Still the active element: the whole window lost the focus.
  if (!button.disabled && document.activeElement !== button) emit('focusSendNow', null)
}

/** What the user typed and the files named; another session's message stays as it came. */
const own = computed(() =>
  props.mail || props.spec ? { typed: props.text, paths: [] } : splitFiles(props.text),
)
const shown = computed(() => {
  const spec = props.spec
  if (!spec) return own.value.typed
  const head = `/${spec.name}`
  const args = (props.text.startsWith(head) ? props.text.slice(head.length) : '').trim()
  return args === '' ? spec.label : texts.queuedCommand(spec.label, args)
})
const cancelLabel = computed(() => (props.spec ? texts.cancelQueued(props.spec.noun) : ''))
</script>

<template>
  <li data-item="queued" data-test="item" class="flex min-w-0 flex-col">
    <div
      class="my-1 flex max-w-[80%] flex-col gap-1 part-narrow:max-w-[92%]"
      :class="mail ? 'items-start self-start' : 'items-end self-end'"
      :data-test="mail ? 'mail' : undefined"
    >
      <MailSource v-if="mail" :mail="mail" />
      <SentPictures v-if="pictures?.length" :ids="pictures" />
      <SentFiles v-if="own.paths.length > 0" :paths="own.paths" />
      <div v-if="shown !== '' || !(pictures?.length || own.paths.length)" class="flex min-w-0 items-center gap-1.5">
        <!-- No whitespace around the text: pre-wrap would show it -->
        <p
          class="min-w-0 rounded-xl border border-dashed border-line-strong bg-surface px-3.5 py-2.5 text-[14px] leading-[1.6] break-words whitespace-pre-wrap text-fg-2"
          data-test="item-text"
        >{{ shown }}</p>
        <button
          v-if="spec?.cancellable && !viewOnly"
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
      <div v-else class="flex items-center gap-2 text-[12px]">
        <span class="text-faint" data-test="queued">{{ texts.queued }}</span>
        <button
          v-if="canSendNow"
          type="button"
          class="rounded-md px-1.5 py-0.5 font-medium text-fg-2 transition-colors duration-100 enabled:hover:bg-sunken enabled:hover:text-fg disabled:text-muted"
          :disabled="sendingNow"
          data-test="send-now"
          @click="emit('sendNow')"
          @focus="emit('focusSendNow', $event.currentTarget as HTMLButtonElement)"
          @blur="onBlur"
        >
          {{ sendingNow ? texts.sendingNow : texts.sendNow }}
        </button>
      </div>
      <p
        v-if="sendNowError"
        class="max-w-full text-[12px] break-words text-error"
        :class="{ 'text-right': !mail }"
        role="alert"
        data-test="send-now-error"
      >
        {{ texts.couldntSendNow(sendNowError) }}
      </p>
    </div>
  </li>
</template>
