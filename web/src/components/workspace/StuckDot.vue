<script setup lang="ts">
// The dot after a file's name whose words are not going to be saved by themselves (PRD-40
// decision 22). Its place is kept while there is none, so that a tab does not change its width.
import { texts } from '../../texts'

defineProps<{ on: boolean }>()
</script>

<template>
  <span
    :role="on ? 'img' : undefined"
    :aria-label="on ? texts.editNotSaved : undefined"
    class="shrink-0 text-[10px] leading-none text-waiting before:content-['●']"
    :class="on ? '' : 'invisible'"
    data-test="tab-dot"
  />
</template>
