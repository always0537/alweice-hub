<script setup lang="ts">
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
