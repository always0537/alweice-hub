<script setup lang="ts">
import { computed } from 'vue'
import type { MachineId } from '../../api'
import { machineOf, machineUnusable } from '../../machines'
import { texts } from '../../texts'
import type { Card } from './model'
import SessionCard from './SessionCard.vue'

const { card, listedOn, selected } = defineProps<{
  card: Card
  listedOn: MachineId
  selected: { machine: MachineId; id: string } | null
  now: number
}>()
const emit = defineEmits<{ delete: [card: Card] }>()

const isSelected = computed(
  () => selected?.machine === card.machine && selected.id === card.session.id,
)
const otherMachine = computed(() =>
  card.machine === listedOn ? null : (machineOf(card.machine)?.name ?? texts.localMachine),
)
</script>

<template>
  <SessionCard
    :session="card.session"
    :machine="card.machine"
    :status="card.status"
    :show-where="card.showWhere"
    :where="card.where"
    :selected="isSelected"
    :now="now"
    :dimmed="machineUnusable(card.machine)"
    :machine-name="otherMachine"
    @delete="emit('delete', card)"
  >
    <p
      v-if="card.team"
      class="flex h-6 items-center px-2.5 text-[11.5px] text-rail-muted"
      data-test="team-summary"
    >
      {{ texts.teamSummary(card.team.count, card.team.working) }}
    </p>
  </SessionCard>
  <li v-if="card.team && card.team.workers.length > 0 && !card.team.collapsed">
    <ul
      class="ml-1.5 flex flex-col gap-1.5 border-l border-rail-line pl-2.5"
      data-test="team-workers"
    >
      <TeamCards
        v-for="w in card.team.workers"
        :key="`${w.machine}/${w.session.id}`"
        :card="w"
        :listed-on="listedOn"
        :selected="selected"
        :now="now"
        @delete="(c) => emit('delete', c)"
      />
    </ul>
  </li>
</template>
