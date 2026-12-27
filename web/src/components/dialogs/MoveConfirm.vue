<script setup lang="ts">
// What moving a plugin of an agent to the Hub will do, under its row, before anything is sent: the
// version the agent gets, what becomes of its own copy, and which other agents get the plugin too. Of a
// copy that is there only for one project, the Hub's is turned on only in that project.
import { computed, onMounted, useId, useTemplateRef } from 'vue'
import {
  agentNameOf,
  hasOwnCopy,
  keyOf,
  pluginKey,
  type PluginsContext,
  waitingButton,
} from '../../pluginView'
import type { FoundPlugin, OutsideMove } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const { found, move, agent, context, busy } = defineProps<{
  found: FoundPlugin
  /** `found.move`. */
  move: OutsideMove
  /** The id of the agent that has it. */
  agent: string
  context: PluginsContext
  /** The plugin is being changed: moving it has to wait. */
  busy: boolean
}>()
const emit = defineEmits<{ cancel: []; move: [] }>()

const titleId = useId()
const cancelEl = useTemplateRef<InstanceType<typeof Btn>>('cancel')
onMounted(() => cancelEl.value?.$el.focus())

const outcome = computed(() => {
  const name = agentNameOf(agent, context)
  const [from, to] = [found.version, move.version]
  if (from !== null && to !== null && from !== to) return texts.movesFromTo(name, from, to)
  const version = to ?? from
  return version === null ? name : texts.movesTo(name, version)
})

const others = computed(() =>
  move.others
    .filter((id) => !hasOwnCopy(context, id, found.name))
    .map((id) => {
      const say = found.project ? texts.alsoInstallsOff : texts.alsoInstalls
      return { id, text: say(agentNameOf(id, context), move.version) }
    }),
)

const notes = computed(() => {
  const said = []
  if (move.savedData) said.push(texts.savedDataStays)
  if (move.unknownSource && !found.project) {
    const { list } = context.followed.state
    const from = list?.marketplaces.find(({ id }) => id === move.marketplace)?.name
    const whose = texts.unknownSource(agentNameOf(agent, context))
    said.push(from === undefined ? whose : `${whose} ${texts.usesTheOneFrom(from)}`)
  }
  if (move.stays !== null && !found.project) said.push(texts.otherCopyStays(move.stays))
  if (move.unchecked) said.push(texts.moveNotChecked)
  return said
})

const explained = computed(() => {
  if (!found.project) return texts.movePluginExplained
  const key = pluginKey(move.marketplace, move.plugin)
  const plugins = context.followed.state.list?.plugins ?? []
  const isInHub = plugins.some((plugin) => plugin.installed && keyOf(plugin) === key)
  return texts.moveProjectPlugin(isInHub, found.enabled)
})
</script>

<template>
  <div
    class="flex flex-col gap-2 rounded-lg border border-line bg-bg px-3 py-2.5"
    role="group"
    :aria-labelledby="titleId"
    data-test="plugin-move-confirm"
  >
    <p :id="titleId" class="text-[13px] font-medium break-words" data-test="plugin-move-title">
      {{ texts.movePluginConfirm(found.name) }}
    </p>
    <ul class="flex flex-col gap-1.5 text-xs break-words">
      <li data-test="plugin-move-agent">{{ outcome }}</li>
      <li v-for="other in others" :key="other.id" data-test="plugin-move-agent">
        {{ other.text }}
      </li>
    </ul>
    <p
      v-for="note in notes"
      :key="note"
      class="text-xs break-words text-fg-2"
      data-test="plugin-move-note"
    >
      {{ note }}
    </p>
    <p class="text-xs text-fg-2" data-test="plugin-move-text">{{ explained }}</p>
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
        @click="!busy && emit('move')"
      >
        {{ texts.movePlugin }}
      </Btn>
    </div>
  </div>
</template>
