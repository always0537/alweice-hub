<script setup lang="ts">
// The Hub's commands offered while `/` and a name are typed at the start of the field to write in
// (PRD-21): each as `/<name> <args>` with what it does. It floats above the field, so it takes no
// room from the conversation. The focus stays in the field the whole time (it is the combobox,
// this the listbox it controls), which is why this does not use `anchoredPopover.ts`: that moves
// the focus into what it opens. `Composer` holds which command is selected and handles the keys;
// an option clicked is picked without the field losing the focus. The names, arguments and
// descriptions are the core's English data, not in `texts.ts` (ADR-21-1).
import type { CommandSpec } from '../../api'
import { texts } from '../../texts'

defineProps<{
  commands: CommandSpec[]
  /** The index of the selected command; -1 for none. */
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
