<script setup lang="ts">
import { useTemplateRef } from 'vue'
import { finishComposition, isLatin } from '../../terminal/composing'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

defineProps<{ canType: boolean }>()
const text = defineModel<string>({ required: true })
const emit = defineEmits<{ send: [] }>()

const field = useTemplateRef<HTMLTextAreaElement>('field')
let composed: string | null = null
let isSendWaiting = false

function readField(): void {
  text.value = field.value!.value
}

function onSend(): void {
  if (composed !== null) {
    isSendWaiting = true
    if (isLatin(composed)) finishComposition(field.value!)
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
</script>

<template>
  <div class="flex shrink-0 flex-col gap-1.5 border-t border-line bg-bg p-1.5" data-test="phone-controls">
    <div class="flex items-end gap-1.5">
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
