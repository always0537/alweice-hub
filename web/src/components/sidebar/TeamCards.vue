<script setup lang="ts">
import { computed } from 'vue'
import type { MachineId } from '../../api'
import { dragOverTeam, dropOnTeam, isOverTeamOf } from '../../conversationDrag'
import { machineOf, machineUnusable } from '../../machines'
import { placeOf } from '../../teams'
import { texts } from '../../texts'
import type { ListedTab } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import type { Card } from './model'
import SessionCard from './SessionCard.vue'

const { card, listedOn, selected } = defineProps<{
  card: Card
  listedOn: MachineId
  selected: ListedTab | null
  now: number
}>()
const emit = defineEmits<{ toggle: [key: string]; delete: [card: Card] }>()

const isSelected = computed(
  () =>
    selected?.kind === 'session' &&
    selected.machine === card.machine &&
    selected.id === card.session.id,
)
const otherMachine = computed(() =>
  card.machine === listedOn ? null : (machineOf(card.machine)?.name ?? texts.localMachine),
)

const isDropTarget = computed(() => isOverTeamOf(placeOf(card)))
const dropMark = computed(() =>
  isDropTarget.value ? 'rounded-lg bg-accent-tint outline-2 outline-accent' : '',
)
</script>

<template>
  <SessionCard
    :session="card.session"
    :machine="card.machine"
    :status="card.light"
    :show-where="card.showWhere"
    :where="card.where"
    :selected="isSelected"
    :now="now"
    :dimmed="machineUnusable(card.machine)"
    :machine-name="otherMachine"
    :class="dropMark"
    :data-drop="isDropTarget || undefined"
    @delete="emit('delete', card)"
    @dragover="dragOverTeam($event, card)"
    @drop="dropOnTeam($event, card)"
  >
    <button
      v-if="card.team"
      type="button"
      class="mt-0.5 flex h-6 max-w-full items-center gap-1.5 rounded-md px-2.5 text-left text-[11.5px] text-rail-muted enabled:hover:bg-rail-raise enabled:hover:text-rail-fg"
      :aria-expanded="card.team.foldable ? !card.team.collapsed : undefined"
      :disabled="!card.team.foldable"
      data-test="team-toggle"
      @click="emit('toggle', card.team.key)"
    >
      <Icon
        v-if="card.team.foldable"
        name="chevron"
        :size="11"
        class="shrink-0 text-rail-faint transition-transform duration-150 motion-reduce:transition-none"
        :class="card.team.collapsed ? '' : 'rotate-90'"
      />
      <span class="truncate" data-test="team-summary">{{
        texts.teamSummary(card.team.count, card.team.working)
      }}</span>
    </button>
  </SessionCard>
  <li
    v-if="card.team && card.team.workers.length > 0 && !card.team.collapsed"
    :class="dropMark"
    @dragover="dragOverTeam($event, card)"
    @drop="dropOnTeam($event, card)"
  >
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
