<script setup lang="ts">
import { computed } from 'vue'
import type { CommandSpec, Mail } from '../../api'
import { shownText } from '../../mail'
import { splitFiles } from '../../messageFiles'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import MailNote from './MailNote.vue'
import MailSource from './MailSource.vue'
import { showsMailText } from './mail'
import SentFiles from './SentFiles.vue'
import SentPictures from './SentPictures.vue'

const props = defineProps<{
  text: string
  pictures?: string[]
  mail?: Mail
  notes?: Mail[]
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
  // Blur also comes when the window loses the focus and, in some browsers, on being disabled.
  if (!button.disabled && document.activeElement !== button) emit('focusSendNow', null)
}

const own = computed(() =>
  props.mail || props.spec ? { typed: shownText(props), paths: [] } : splitFiles(props.text),
)
const shown = computed(() => {
  const spec = props.spec
  if (!spec) return own.value.typed
  const head = `/${spec.name}`
  const args = (props.text.startsWith(head) ? props.text.slice(head.length) : '').trim()
  return args === '' ? spec.label : texts.queuedCommand(spec.label, args)
})
const showsText = computed(() => {
  if (shown.value !== '') return true
  if (props.pictures?.length || own.value.paths.length) return false
  return !props.mail || showsMailText(props.mail, props.text)
})
const cancelLabel = computed(() => (props.spec ? texts.cancelQueued(props.spec.noun) : ''))
</script>

<template>
  <li data-item="queued" data-test="item" class="flex min-w-0 flex-col">
    <MailNote v-for="(note, i) in notes" :key="i" :mail="note" queued />
    <div
      class="my-1 flex max-w-[80%] flex-col gap-1 part-narrow:max-w-[92%]"
      :class="mail ? 'items-start self-start' : 'items-end self-end'"
      :data-test="mail ? 'mail' : undefined"
    >
      <MailSource v-if="mail" :mail="mail" />
      <SentPictures v-if="pictures?.length" :ids="pictures" />
      <SentFiles v-if="own.paths.length > 0" :paths="own.paths" />
      <div v-if="showsText" class="flex min-w-0 items-center gap-1.5">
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
