<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { cleanTyped, cutToLimit, normalizeName } from '../../sessionName'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import Icon from './Icon.vue'

const { value, placeholder, busy } = defineProps<{
  value: string
  placeholder: string
  busy: boolean
}>()
const emit = defineEmits<{ save: [title: string]; cancel: [] }>()

const field = ref<HTMLInputElement>()
const onTouch = touchPrimary()

// Disabling the field can make the browser take the focus away, which must not cancel the save.
let saving = false
watch(
  () => busy,
  (now, before) => {
    if (before && !now) saving = false
  },
)

onMounted(() => {
  field.value!.value = value
  field.value!.focus()
  field.value!.select()
})

function onInput() {
  const el = field.value!
  const cleaned = cleanTyped(el.value)
  const kept = cutToLimit(cleaned)
  if (kept === el.value) return
  const caret = el.selectionStart
  el.value = kept
  const at = kept === cleaned ? caret : null
  el.setSelectionRange(at ?? kept.length, at ?? kept.length)
}

// The browser drops line breaks from what is pasted into a one-line field.
function onPaste(e: ClipboardEvent) {
  const pasted = e.clipboardData?.getData('text/plain')
  if (pasted === undefined) return
  e.preventDefault()
  const el = field.value!
  const end = el.value.length
  el.setRangeText(cleanTyped(pasted), el.selectionStart ?? end, el.selectionEnd ?? end, 'end')
  onInput()
}

function onEnter(e: KeyboardEvent) {
  if (e.isComposing) return
  e.preventDefault()
  submit()
}

function submit() {
  if (busy || saving) return
  const name = normalizeName(field.value!.value)
  if (name === '' || name === normalizeName(value)) {
    emit('cancel')
    return
  }
  saving = true
  emit('save', name)
}

function cancel() {
  if (busy || saving) return
  emit('cancel')
}
</script>

<template>
  <span class="flex items-center">
    <input
      ref="field"
      type="text"
      class="h-full min-w-0 flex-1 bg-transparent focus:outline-none"
      :placeholder="placeholder"
      :aria-label="texts.fieldName"
      :disabled="busy"
      autocomplete="off"
      enterkeyhint="done"
      data-test="rename-input"
      @input="onInput"
      @paste="onPaste"
      @keydown.enter="onEnter"
      @keydown.esc.stop.prevent="cancel"
      @blur="cancel"
    />
    <button
      v-if="onTouch"
      type="button"
      class="-mr-1 grid h-full w-8 shrink-0 place-items-center text-accent disabled:cursor-wait"
      :aria-label="texts.save"
      :disabled="busy"
      data-test="rename-save"
      @mousedown.prevent
      @click="submit"
    >
      <Icon name="check" :size="16" />
    </button>
  </span>
</template>
