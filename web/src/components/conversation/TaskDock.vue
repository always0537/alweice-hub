<script setup lang="ts">
// The agent's to-do list, as a card above the composer (PRD-11): shown while the list has an
// entry that is not completed, its title the count completed out of all. It starts closed and
// opens to the list, completed entries struck through; it remembers whether it is open while the
// list changes (the conversation view gives it a new instance for another session). The list is
// the conversation's to-do state (`todoStateKey`), shown as text only.
import { computed, inject, ref } from 'vue'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { todoState, todoStateKey } from './todos'

const todos = inject(
  todoStateKey,
  computed(() => todoState([])),
)

const list = computed(() => {
  const now = todos.value.list
  return now !== null && now.some((t) => t.status !== 'completed') ? now : null
})
const done = computed(() => list.value?.filter((t) => t.status === 'completed').length ?? 0)

const open = ref(false)
const label = computed(() => (open.value ? texts.hideTasks : texts.showTasks))
</script>

<template>
  <div v-if="list" class="mb-2 rounded-xl border border-line bg-surface shadow-sm" data-test="task-dock">
    <div class="flex min-h-9 items-center gap-2 pr-1.5 pl-3">
      <Icon name="list" :size="15" class="shrink-0 text-faint" />
      <span class="min-w-0 flex-1 truncate text-[13.5px] text-fg-2" data-test="task-dock-title">{{
        texts.tasks(done, list.length)
      }}</span>
      <button
        type="button"
        class="inline-grid size-7 shrink-0 place-items-center rounded-md text-faint transition-colors duration-100 hover:bg-sunken hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none motion-reduce:transition-none"
        :aria-label="label"
        :data-tip="label"
        :aria-expanded="open"
        data-test="task-dock-toggle"
        @click="open = !open"
      >
        <Icon
          name="chevron"
          :size="13"
          class="transition-transform duration-150 motion-reduce:transition-none"
          :class="open ? 'rotate-90' : '-rotate-90'"
        />
      </button>
    </div>
    <ol
      v-if="open"
      class="scroll-thin flex max-h-56 flex-col gap-1 overflow-y-auto border-t border-line px-3 py-2 text-[13.5px]"
      data-test="task-list"
    >
      <li
        v-for="(task, i) in list"
        :key="i"
        class="flex min-w-0 items-center gap-2"
        :class="task.status === 'completed' ? 'text-faint line-through' : 'text-fg-2'"
        :data-status="task.status"
        data-test="task-item"
      >
        <span
          class="mark shrink-0"
          :class="task.status === 'in_progress' ? 'mark-working' : 'invisible'"
          aria-hidden="true"
        />
        <span class="min-w-0 break-words">{{ task.text }}</span>
      </li>
    </ol>
  </div>
</template>
