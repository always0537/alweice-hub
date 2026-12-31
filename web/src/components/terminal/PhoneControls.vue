<script setup lang="ts">
import { computed, useTemplateRef } from 'vue'
import { finishComposition, isPlainWord } from '../../terminal/composing'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import type { Key } from './TerminalPanel.vue'

const { canType, isDirect, isCtrlHeld } = defineProps<{
  canType: boolean
  isDirect: boolean
  isCtrlHeld: boolean
}>()
const text = defineModel<string>({ required: true })
const emit = defineEmits<{
  send: []
  press: [key: Key]
  interrupt: []
  holdCtrl: []
  paste: []
  switchTyping: []
}>()

interface KeyButton {
  test: string
  label: string
  shown: string
  isPressed?: boolean
  act(): void
}

const keyOf = (key: Key, shown: string = texts.terminalKeys[key]): KeyButton => ({
  test: `key-${key}`,
  label: texts.terminalKeys[key],
  shown,
  act: () => emit('press', key),
})

const { ctrl, ctrlC } = texts.terminalKeys
const keys = computed<KeyButton[]>(() => [
  keyOf('Escape'),
  keyOf('Tab'),
  { test: 'key-ctrl', label: ctrl, shown: ctrl, isPressed: isCtrlHeld, act: () => emit('holdCtrl') },
  { test: 'key-ctrl-c', label: ctrlC, shown: ctrlC, act: () => emit('interrupt') },
  { test: 'key-paste', label: texts.paste, shown: texts.paste, act: () => emit('paste') },
  keyOf('ArrowLeft', '←'),
  keyOf('ArrowUp', '↑'),
  keyOf('ArrowDown', '↓'),
  keyOf('ArrowRight', '→'),
])

const field = useTemplateRef<HTMLTextAreaElement>('field')
defineExpose({ focus: () => field.value?.focus({ preventScroll: true }) })

let composed: string | null = null
let isSendWaiting = false

function readField(): void {
  text.value = field.value!.value
}

function onSend(): void {
  if (composed !== null) {
    isSendWaiting = true
    if (isPlainWord(composed)) finishComposition(field.value!)
    return
  }
  readField()
  emit('send')
}

function onComposed(e: CompositionEvent): void {
  composed = null
  const isSending = isSendWaiting && e.data !== ''
  isSendWaiting = false
  if (isSending) onSend()
}

const keyLook =
  'inline-grid h-10 min-w-0 place-items-center rounded-lg border text-[13px] font-medium transition-colors duration-100 disabled:opacity-40'
const lookOf = (isPressed = false) => [
  keyLook,
  isPressed ? 'border-accent bg-accent text-accent-ink' : 'border-line bg-surface text-fg',
]
</script>

<template>
  <div class="flex shrink-0 flex-col gap-1.5 border-t border-line bg-bg p-1.5" data-test="phone-controls">
    <div class="grid grid-cols-5 gap-1.5" @pointerdown.prevent @mousedown.prevent>
      <button
        v-for="key in keys"
        :key="key.test"
        type="button"
        :class="lookOf(key.isPressed)"
        :disabled="!canType"
        :aria-label="key.label"
        :aria-pressed="key.isPressed"
        :data-test="key.test"
        @click="key.act"
      >
        {{ key.shown }}
      </button>
      <button
        type="button"
        :class="lookOf(isDirect)"
        :disabled="!canType"
        :aria-label="texts.directTyping"
        :aria-pressed="isDirect"
        data-test="direct-typing"
        @click="emit('switchTyping')"
      >
        <Icon name="keyboard" />
      </button>
    </div>
    <div v-show="!isDirect" class="flex items-end gap-1.5">
      <textarea
        ref="field"
        :value="text"
        rows="1"
        autocapitalize="off"
        autocomplete="off"
        autocorrect="off"
        spellcheck="false"
        :aria-label="texts.typeACommand"
        :placeholder="texts.typeACommand"
        class="scroll-thin field-sizing-content block max-h-28 min-h-10 min-w-0 flex-1 resize-none overflow-y-auto rounded-lg border border-line bg-surface px-3 py-2 font-mono text-[16px] leading-[22px] text-fg outline-none placeholder:text-faint focus:border-line-strong"
        data-test="terminal-field"
        @input="readField"
        @compositionstart="composed = ''"
        @compositionupdate="composed = $event.data"
        @compositionend="onComposed"
      />
      <button
        type="button"
        class="inline-grid size-10 shrink-0 place-items-center rounded-full bg-fg text-bg transition-colors duration-100 disabled:opacity-40"
        :disabled="!canType"
        :aria-label="texts.send"
        data-test="terminal-send"
        @pointerdown.prevent
        @mousedown.prevent
        @click="onSend"
      >
        <Icon name="send" />
      </button>
    </div>
  </div>
</template>
