<script setup lang="ts">
import type { MachineId } from '../../api'
import { texts } from '../../texts'
import type { ListedTab } from '../../workspace/tabs'
import type {
  Card,
  ScheduleGroup,
  StillRunning,
  TerminalCard as TerminalCardData,
} from './model'
import SchedulesFold from './SchedulesFold.vue'
import TeamCards from './TeamCards.vue'
import TerminalCard from './TerminalCard.vue'

defineProps<{
  cards: Card[]
  terminals: TerminalCardData[]
  schedules?: ScheduleGroup | null
  undivided?: boolean
  machine: MachineId
  selected: ListedTab | null
  now: number
}>()
const emit = defineEmits<{
  toggle: [key: string]
  delete: [card: Card]
  stillRunning: [terminal: StillRunning]
}>()

function tellRunning({ machine, terminal: { id, name } }: TerminalCardData, programs: string[]) {
  emit('stillRunning', { machine, id, name, programs })
}
</script>

<template>
  <ul
    class="ml-1.5 flex flex-col gap-1.5 border-l border-rail-line pt-0.5 pl-2.5"
    data-test="card-list"
  >
    <li v-if="schedules">
      <SchedulesFold :group="schedules" :now="now" @toggle="emit('toggle', schedules.key)" />
    </li>
    <TeamCards
      v-for="c in cards"
      :key="c.session.id"
      :card="c"
      :listed-on="machine"
      :selected="selected"
      :now="now"
      @toggle="(key) => emit('toggle', key)"
      @delete="(card) => emit('delete', card)"
    />
    <li
      v-if="terminals.length > 0 && !undivided"
      class="flex items-center gap-2 pt-0.5 text-[11px] text-rail-faint"
      data-test="terminals-line"
    >
      {{ texts.terminals }}
      <span class="h-px flex-1 bg-rail-line" aria-hidden="true" />
    </li>
    <TerminalCard
      v-for="t in terminals"
      :key="t.terminal.id"
      :card="t"
      :selected="selected"
      :now="now"
      @still-running="(programs) => tellRunning(t, programs)"
    />
  </ul>
</template>
