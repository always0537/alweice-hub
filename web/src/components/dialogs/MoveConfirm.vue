<script setup lang="ts">
// What moving a plugin to the Hub will do, in its row, before anything is sent: the version each
// agent with a copy of the user's own gets, which copies stay, and which other agents get it too.
import { computed, onMounted, useId, useTemplateRef } from 'vue'
import { canMove, type PluginsContext, waitingButton, whyNotMoved } from '../../pluginView'
import type { OwnCopy, PluginMove } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const { name, move, context, busy } = defineProps<{
  /** The plugin's. */
  name: string
  move: PluginMove
  context: PluginsContext
  /** The plugin is being changed: moving it has to wait. */
  busy: boolean
}>()
const emit = defineEmits<{ cancel: []; move: [agents: string[]] }>()

const titleId = useId()
const cancelEl = useTemplateRef<InstanceType<typeof Btn>>('cancel')
onMounted(() => cancelEl.value?.$el.focus())

function outcome(own: OwnCopy, agentName: string): string {
  if (!canMove(own)) {
    return texts.staysAsItIs(agentName, whyNotMoved(own, context, texts.staysBecause) ?? '')
  }
  const [from, to] = [own.version, move.version]
  if (from !== null && to !== null && from !== to) return texts.movesFromTo(agentName, from, to)
  const version = to ?? from
  return version === null ? agentName : texts.movesTo(agentName, version)
}

function notes(own: OwnCopy, agentName: string): string[] {
  if (!canMove(own)) return []
  const said = []
  if (own.savedData) said.push(texts.savedDataStays)
  if (own.unknownSource) said.push(texts.unknownSource(agentName))
  if (own.stays !== null) said.push(texts.otherCopyStays(own.stays))
  return said
}

const nameOf = (id: string) =>
  context.followed.state.list?.agents.find((agent) => agent.id === id)?.name ?? id
const agents = computed(() => [
  ...move.agents.map((own) => {
    const agentName = nameOf(own.id)
    return { id: own.id, text: outcome(own, agentName), notes: notes(own, agentName) }
  }),
  ...(move.others ?? []).map((id) => ({
    id,
    text: texts.alsoInstalls(nameOf(id), move.version),
    notes: [],
  })),
])

const submit = () => emit('move', move.agents.filter(canMove).map((own) => own.id))
</script>

<template>
  <div
    class="flex flex-col gap-2 rounded-lg border border-line bg-surface px-3 py-2.5"
    role="group"
    :aria-labelledby="titleId"
    data-test="plugin-move-confirm"
  >
    <p :id="titleId" class="text-[13px] font-medium break-words" data-test="plugin-move-title">
      {{ texts.movePluginConfirm(name) }}
    </p>
    <ul class="flex flex-col gap-1.5">
      <li v-for="agent in agents" :key="agent.id" class="text-xs" data-test="plugin-move-agent">
        <p class="break-words">{{ agent.text }}</p>
        <p v-for="note in agent.notes" :key="note" class="break-words text-fg-2">{{ note }}</p>
      </li>
    </ul>
    <p v-if="move.unchecked" class="text-xs text-fg-2" data-test="plugin-move-unchecked">
      {{ texts.moveNotChecked }}
    </p>
    <p class="text-xs text-fg-2" data-test="plugin-move-text">{{ texts.movePluginExplained }}</p>
    <div class="flex justify-end gap-2">
      <Btn
        ref="cancel"
        size="sm"
        variant="quiet"
        data-test="plugin-cancel-move"
        @click="emit('cancel')"
      >
        {{ texts.cancel }}
      </Btn>
      <Btn
        size="sm"
        :class="waitingButton"
        :aria-disabled="busy || undefined"
        data-test="plugin-confirm-move"
        @click="submit"
      >
        {{ texts.movePlugin }}
      </Btn>
    </div>
  </div>
</template>
