<script setup lang="ts">
import { computed, inject, ref } from 'vue'
import { texts } from '../../texts'
import DockCard from './DockCard.vue'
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
</script>

<template>
  <DockCard
    v-if="list"
    v-model:open="open"
    test-id="task-dock"
    icon="list"
    :show-label="texts.showTasks"
    :hide-label="texts.hideTasks"
  >
    <template #title>{{ texts.tasks(done, list.length) }}</template>
    <ol
      class="scroll-thin flex max-h-56 flex-col gap-1 overflow-y-auto px-3 py-2 text-[13.5px]"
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
  </DockCard>
</template>
