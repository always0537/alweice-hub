<script setup lang="ts">
// The field to write in, as in V1: the model and permission mode chips and the details button on
// the toolbar under it, and on the right one round button in one place, Send while no turn runs
// and Stop while one does. Enter sends (while a turn runs the core queues it); Shift+Enter, and
// Enter while an input method is composing, go to the next line. The view holds what is typed and
// does the sending; this only shows it. Left of Send or Stop, the context the agent last said it
// uses, once it has said, and the compact button (PRD-21): it compacts the conversation, also with
// nothing typed, and cannot be pressed while a compaction is queued or running, or while sending.
import { computed } from 'vue'
import type { Choice, ContextUsage } from '../../api'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import Select from '../ui/Select.vue'
import ContextMeter from './ContextMeter.vue'

const props = defineProps<{
  turnRunning: boolean
  canSend: boolean
  stopping: boolean
  models: Choice[] | null | undefined
  model: string | null | undefined
  modes: Choice[] | null | undefined
  mode: string | null | undefined
  sendError: string
  stopError: string
  switchError: string
  // Missing is the same as null: no meter.
  usage?: ContextUsage | null
  // A compaction is queued or running (`compactionBusy`).
  compactBusy: boolean
  // Something typed or a command is on its way to the core.
  sending: boolean
}>()
const text = defineModel<string>({ required: true })
const emit = defineEmits<{
  send: []
  stop: []
  pickModel: [id: string]
  pickMode: [id: string]
  compact: []
}>()

// A chip only shows once the agent has said what is in use: a guess would show the wrong
// model or mode. A current value the list doesn't have (a model id a turn named) is added as is.
const asOptions = (list: Choice[] | null | undefined, current: string | null | undefined) => {
  if (!current || !list || list.length === 0) return []
  const options = list.map((c) => ({ id: c.id, label: c.name }))
  if (!options.some((o) => o.id === current)) options.unshift({ id: current, label: current })
  return options
}
const modelOptions = computed(() => asOptions(props.models, props.model))
const modeOptions = computed(() => asOptions(props.modes, props.mode))

function onKey(e: KeyboardEvent) {
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return
  e.preventDefault()
  emit('send')
}

const round =
  'inline-grid size-8 shrink-0 place-items-center rounded-full bg-fg text-bg transition-colors duration-100 enabled:hover:opacity-85 disabled:opacity-40'
const errorText = 'text-[13px] text-error'
// An icon button without a background, unlike Send and Stop.
const plain =
  'inline-grid size-8 shrink-0 place-items-center rounded-full text-muted transition-colors duration-100 enabled:hover:bg-sunken enabled:hover:text-fg disabled:opacity-40'
</script>

<template>
  <div data-test="chat">
    <div
      class="rounded-xl border border-line bg-surface shadow-sm transition-colors duration-150 focus-within:border-line-strong motion-reduce:transition-none"
    >
      <textarea
        id="chat-input"
        v-model="text"
        rows="2"
        :aria-label="turnRunning ? texts.messagePlaceholderBusy : texts.messagePlaceholder"
        :placeholder="turnRunning ? texts.messagePlaceholderBusy : texts.messagePlaceholder"
        class="scroll-thin block max-h-[220px] min-h-14 w-full resize-none overflow-y-auto rounded-t-xl bg-transparent px-4 pt-3 pb-1 text-[14px] leading-[1.6] text-fg outline-none placeholder:text-faint"
        data-test="chat-input"
        @keydown="onKey"
      />
      <div class="flex min-w-0 items-center gap-1 px-2 pt-1 pb-2">
        <span id="session-model-label" class="sr-only">{{ texts.modelLabel }}</span>
        <span id="session-mode-label" class="sr-only">{{ texts.permissionMode }}</span>
        <span v-if="modelOptions.length > 0" class="min-w-0" data-test="model-menu">
          <Select
            id="session-model"
            variant="chip"
            :model-value="model ?? ''"
            :options="modelOptions"
            labelledby="session-model-label"
            @update:model-value="emit('pickModel', $event)"
          />
        </span>
        <span v-if="modeOptions.length > 0" class="min-w-0" data-test="mode-menu">
          <Select
            id="session-mode"
            variant="chip"
            icon="shield"
            :model-value="mode ?? ''"
            :options="modeOptions"
            labelledby="session-mode-label"
            @update:model-value="emit('pickMode', $event)"
          />
        </span>
        <slot name="more" />
        <div class="ml-auto flex shrink-0 items-center gap-2">
          <ContextMeter v-if="usage" :usage="usage" />
          <button
            type="button"
            :class="plain"
            :disabled="compactBusy || sending"
            :aria-label="texts.compactConversation"
            :data-tip="compactBusy ? texts.compactionBusy : texts.compactConversation"
            data-test="compact"
            @click="emit('compact')"
          >
            <Icon name="compact" :size="15" />
          </button>
          <span v-if="stopping" class="text-[12.5px] text-muted" aria-hidden="true">{{
            texts.stopping
          }}</span>
          <button
            v-if="turnRunning"
            type="button"
            :class="round"
            :disabled="stopping"
            :aria-label="stopping ? texts.stopping : texts.stop"
            :data-tip="stopping ? texts.stopping : texts.stop"
            data-test="stop"
            @click="emit('stop')"
          >
            <Icon name="stop" :size="14" />
          </button>
          <button
            v-else
            type="button"
            :class="round"
            :disabled="!canSend"
            :aria-label="texts.send"
            :data-tip="texts.send"
            data-test="send"
            @click="emit('send')"
          >
            <Icon name="send" :size="15" />
          </button>
        </div>
      </div>
    </div>
    <p v-if="switchError" :class="[errorText, 'mt-1.5']" role="alert" data-test="switch-error">
      {{ switchError }}
    </p>
    <p v-if="sendError" :class="[errorText, 'mt-1.5']" role="alert" data-test="send-error">
      {{ sendError }}
    </p>
    <p v-if="stopError" :class="[errorText, 'mt-1.5']" role="alert" data-test="stop-error">
      {{ stopError }}
    </p>
    <p class="mt-1.5 px-1 text-[12px] text-faint" data-test="chat-hint">
      {{ texts.messageHint }}
    </p>
  </div>
</template>
