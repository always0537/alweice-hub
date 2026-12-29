<script setup lang="ts">
// The switch of a marketplace or a plugin that has it update itself, with its name beside it, which
// can be pressed too.
import { texts } from '../../texts'
import Switch from '../ui/Switch.vue'

defineProps<{ on: boolean; busy: boolean }>()
const emit = defineEmits<{ change: [on: boolean] }>()
</script>

<template>
  <label
    class="flex min-h-8 w-fit items-center gap-2 text-xs text-muted"
    :class="!busy && 'cursor-pointer'"
  >
    <Switch :on="on" :label="texts.autoUpdate" :busy="busy" @change="emit('change', $event)" />
    {{ texts.autoUpdate }}
  </label>
</template>
