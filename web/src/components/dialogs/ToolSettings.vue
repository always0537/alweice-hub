<script setup lang="ts">
// What agents may do with a tool of a service, or with a group of them (PRD-72).
import type { ToolSetting } from '../../services'
import { texts } from '../../texts'

/** `value`: `null` when the tools of the group differ. */
const { value } = defineProps<{ label: string; value: ToolSetting | null }>()
const emit = defineEmits<{ change: [setting: ToolSetting] }>()

const SETTINGS: ToolSetting[] = ['off', 'ask', 'allow']

function press(setting: ToolSetting) {
  if (setting !== value) emit('change', setting)
}
</script>

<template>
  <div
    role="group"
    :aria-label="label"
    class="inline-flex shrink-0 gap-0.5 rounded-lg border border-line bg-sunken p-0.5"
  >
    <button
      v-for="setting in SETTINGS"
      :key="setting"
      type="button"
      class="inline-flex h-[26px] items-center rounded-md px-2 text-xs whitespace-nowrap transition-colors duration-100 hover:text-fg motion-reduce:transition-none"
      :class="value === setting ? 'bg-surface font-medium text-fg shadow-sm' : 'text-muted'"
      :aria-pressed="value === setting"
      :data-test="`tool-${setting}`"
      @click="press(setting)"
    >
      {{ texts.toolSetting[setting] }}
    </button>
  </div>
</template>
