<script setup lang="ts">
import { computed, ref } from 'vue'
import { changeTerminal, reasonOf } from '../../api'
import { machineUnusable } from '../../machines'
import { terminalPath } from '../../paths'
import { endTerminal, openTerminal, terminalNames } from '../../terminals'
import { texts } from '../../texts'
import type { ListedTab } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import type { TerminalCard } from './model'
import RailCard from './RailCard.vue'

const { card, selected } = defineProps<{
  card: TerminalCard
  selected: ListedTab | null
  now: number
}>()
const emit = defineEmits<{ stillRunning: [programs: string[]] }>()

const terminal = computed(() => card.terminal)
const isSelected = computed(
  () =>
    selected?.kind === 'terminal' &&
    selected.machine === card.machine &&
    selected.id === terminal.value.id,
)
const savePin = (pinned: boolean) => changeTerminal(card.machine, terminal.value.id, { pinned })

const isEnding = ref(false)
const endError = ref('')

async function end() {
  isEnding.value = true
  endError.value = ''
  try {
    const ended = await endTerminal(card.machine, terminal.value.id, false)
    if (ended !== 'ended') emit('stillRunning', ended.busy)
  } catch (e) {
    endError.value = reasonOf(e)
  } finally {
    isEnding.value = false
  }
}
</script>

<template>
  <RailCard
    kind="terminal"
    :id="terminal.id"
    :machine="card.machine"
    :to="terminalPath(card.machine, terminal.id)"
    :title="terminal.name"
    :name="terminal.name"
    :placeholder="texts.terminal"
    :state="terminal.state"
    :status="card.status"
    :used-at="terminal.lastTypedAt ?? terminal.createdAt"
    :now="now"
    :selected="isSelected"
    :dimmed="machineUnusable(card.machine)"
    can-pin
    :pinned="terminal.pinnedAt !== null"
    :save-pin="savePin"
    :names="terminalNames"
    :close-label="texts.endTerminal(terminal.name)"
    :closing="isEnding"
    :close-error="endError"
    @open="openTerminal(card.machine, terminal.id)"
    @close="end"
  >
    <template #line>
      <Icon name="terminal" :size="12" class="shrink-0 text-rail-faint" />
      <span class="min-w-0 truncate" :data-tip="terminal.cwd" data-test="terminal-where">{{
        card.showWhere ? card.where : texts.terminal
      }}</span>
    </template>
  </RailCard>
</template>
