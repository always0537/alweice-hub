<script setup lang="ts">
import { computed } from 'vue'
import type { Person } from '../../pulls'
import { texts } from '../../texts'

const { person } = defineProps<{ person: Person }>()

const rings = {
  approved: 'ring-2 ring-idle',
  changes: 'ring-2 ring-error',
  waiting: '',
}
const initial = computed(() => [...person.name.trim()][0]?.toUpperCase() ?? '?')
const name = computed(() =>
  texts.nameWithDetails(person.name, [texts.reviewerStatus[person.status]]),
)
</script>

<template>
  <span
    class="grid size-5 shrink-0 place-items-center rounded-full bg-line text-[10px] leading-none font-semibold text-fg-2"
    :class="rings[person.status]"
    role="img"
    :aria-label="name"
    :data-tip="name"
    :data-status="person.status"
    data-test="pull-person"
    >{{ initial }}</span
  >
</template>
