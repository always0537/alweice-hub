<script setup lang="ts">
import type { CommandSpec } from '../../api'
import { texts } from '../../texts'

defineProps<{
  commands: CommandSpec[]
  active: number
  listId: string
  optionId: (spec: CommandSpec) => string
}>()
const emit = defineEmits<{ pick: [spec: CommandSpec] }>()
</script>

<template>
  <ul
    :id="listId"
    role="listbox"
    :aria-label="texts.slashCommands"
    class="absolute bottom-full left-0 z-[6] mb-1.5 w-full max-w-[420px] overflow-hidden rounded-lg border border-line bg-surface py-1 shadow-md"
    data-test="slash-menu"
  >
    <li
      v-for="(spec, i) in commands"
      :id="optionId(spec)"
      :key="spec.name"
      role="option"
      :aria-selected="i === active"
      class="flex min-w-0 cursor-pointer flex-col px-3 py-1.5 hover:bg-surface-hover"
      :class="i === active ? 'bg-sunken' : ''"
      data-test="slash-option"
      :data-name="spec.name"
      @mousedown.prevent="emit('pick', spec)"
    >
      <span class="truncate font-mono text-[13px] text-fg">{{
        texts.slashCommand(spec.name, spec.args)
      }}</span>
      <span class="truncate text-[12.5px] text-muted">{{ spec.description }}</span>
    </li>
  </ul>
</template>
