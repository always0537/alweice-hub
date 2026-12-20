<script setup lang="ts">
// A name typed in a row of the tree (PRD-38 C6a): it opens focused, with the name selected (a
// file's without its extension). Enter sends what is typed, even nothing (the core says why that
// is no name); Escape cancels. Leaving it cancels nothing: the reason shown beside it may be what
// the user went to read. Not RenameField: that one cancels on blur and cuts conversation names.
import { onMounted, useTemplateRef } from 'vue'

const { value, dir, error, busy } = defineProps<{
  value: string
  dir: boolean
  label: string
  error: string | null
  busy: boolean
}>()
const emit = defineEmits<{ save: [name: string]; cancel: [] }>()

const field = useTemplateRef<HTMLInputElement>('field')

onMounted(() => {
  const el = field.value!
  el.value = value
  el.focus()
  const dot = value.lastIndexOf('.')
  el.setSelectionRange(0, !dir && dot > 0 ? dot : value.length)
})

function onKey(e: KeyboardEvent) {
  if (e.key === 'Enter') {
    e.preventDefault()
    if (!busy) emit('save', field.value!.value)
  } else if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    emit('cancel')
  }
}
</script>

<template>
  <div class="relative min-w-0 flex-1">
    <input
      ref="field"
      class="h-6 w-full min-w-0 rounded-md border bg-bg px-1.5 text-[13px] text-fg focus:outline-none"
      :class="error ? 'border-error' : 'border-accent'"
      spellcheck="false"
      autocomplete="off"
      :aria-label="label"
      :aria-invalid="error !== null || undefined"
      :readonly="busy"
      data-test="tree-name-field"
      @keydown="onKey"
    />
    <p
      v-if="error"
      role="alert"
      class="absolute top-full left-0 z-10 mt-0.5 max-w-[260px] rounded-md border border-line bg-surface px-2 py-1 text-[12px] text-error shadow-md"
      data-test="tree-name-error"
    >
      {{ error }}
    </p>
  </div>
</template>
