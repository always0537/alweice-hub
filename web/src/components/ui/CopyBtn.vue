<script setup lang="ts">
// A small Copy button: says Copied, or Couldn't copy when the clipboard refuses, then Copy (or its
// own words) again.
import { computed } from 'vue'
import { texts } from '../../texts'
import { useCopy } from '../../useCopy'
import Icon from './Icon.vue'

const props = defineProps<{
  text: string
  label: string
  /** The words on it instead of Copy. */
  caption?: string
}>()
const { state, copy } = useCopy()

const shown = computed(() =>
  state.value === 'copied' ? texts.copied : state.value === 'failed' ? texts.copyFailed : (props.caption ?? texts.copy),
)
const color = computed(() =>
  state.value === 'copied' ? 'text-idle' : state.value === 'failed' ? 'text-error' : 'text-muted',
)
</script>

<template>
  <button
    type="button"
    :aria-label="props.label"
    class="inline-flex items-center gap-1 rounded-sm border border-transparent px-[7px] py-0.5 text-[11.5px] transition-colors duration-100 hover:border-line hover:bg-surface-hover hover:text-fg"
    :class="color"
    @click="copy(props.text)"
  >
    <Icon :name="state === 'copied' ? 'check' : 'copy'" :size="12" />
    <span>{{ shown }}</span>
  </button>
</template>
