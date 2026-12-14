<script setup lang="ts">
// A conversation's name, edited in place. It opens with the name as it is, focused and selected.
// Enter saves the name as the core would save it; Escape, leaving the field, an empty name or the
// same name cancel. Line breaks and control characters become spaces as they are typed or
// pasted, and the name stops at its grapheme limit. Saving itself is the parent's.
import { onMounted, ref, watch } from 'vue'
import { cleanTyped, cutToLimit, normalizeName } from '../../sessionName'
import { texts } from '../../texts'

const { value, placeholder, busy } = defineProps<{
  /** The name now; empty when there is none. */
  value: string
  placeholder: string
  /** A save is under way: the field is disabled and leaving it does not cancel. */
  busy: boolean
}>()
const emit = defineEmits<{ save: [title: string]; cancel: [] }>()

const field = ref<HTMLInputElement>()

// From `save` until `busy` has turned true and back: disabling the field can make the browser
// take the focus away, which must not cancel the save.
let saving = false
watch(
  () => busy,
  (now, before) => {
    if (before && !now) saving = false
  },
)

// Set once: a new name arriving while editing does not overwrite what is typed.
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
  // Same length when only characters were replaced, so the caret can stay.
  const caret = el.selectionStart
  el.value = kept
  const at = kept === cleaned ? caret : null
  el.setSelectionRange(at ?? kept.length, at ?? kept.length)
}

// The browser drops line breaks from what is pasted into a one-line field instead of turning
// them into spaces, so the text is put in here.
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
  <input
    ref="field"
    type="text"
    :placeholder="placeholder"
    :aria-label="texts.fieldName"
    :disabled="busy"
    autocomplete="off"
    data-test="rename-input"
    @input="onInput"
    @paste="onPaste"
    @keydown.enter="onEnter"
    @keydown.esc.stop.prevent="cancel"
    @blur="cancel"
  />
</template>
