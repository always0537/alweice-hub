<script setup lang="ts">
// The plugins of one conversation's project, read for as long as this is mounted. As in the
// Plugins dialog, a row never moves: what a later reading adds goes to the end.
import { computed, onBeforeUnmount, ref, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import { machineNameOf } from '../../pluginView'
import { followProjectPlugins, type ProjectPluginList } from '../../projectPlugins'
import { sessionsOf } from '../../sessions'
import { texts } from '../../texts'
import { openPlugins, ui } from '../../ui'
import Btn from '../ui/Btn.vue'
import ProjectPluginRow from './ProjectPluginRow.vue'

const { machine, sessionId } = defineProps<{ machine: MachineId; sessionId: string }>()
const emit = defineEmits<{ read: [list: ProjectPluginList | null] }>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

const followed = followProjectPlugins(machine, sessionId)
onBeforeUnmount(followed.stop)
const state = followed.state
watch(
  () => state.list,
  (list) => emit('read', list),
  { immediate: true },
)
watch(
  () => {
    const s = sessionsOf(machine).sessions?.find((s) => s.id === sessionId)
    return s !== undefined && s.state !== 'ended'
  },
  (isRunning) => followed.runChanged(isRunning),
  // Ending and running again at once must not pass for no change.
  { flush: 'sync' },
)

const order = ref<string[]>([])
watch(
  () => state.list,
  (list) => {
    const known = new Set(order.value)
    const fresh = list?.plugins.map((p) => p.name).filter((name) => !known.has(name)) ?? []
    order.value = [...order.value, ...fresh]
  },
)
const plugins = computed(() => {
  const byName = new Map(state.list?.plugins.map((plugin) => [plugin.name, plugin]))
  return order.value.flatMap((name) => byName.get(name) ?? [])
})

const wanted = computed(() => ui.query.trim())
const shown = computed(() => {
  const word = wanted.value.toLowerCase()
  return plugins.value.filter((plugin) =>
    [plugin.name, plugin.description].some((text) => text?.toLowerCase().includes(word)),
  )
})
</script>

<template>
  <div
    ref="root"
    tabindex="-1"
    class="flex flex-col gap-3 outline-none"
    data-test="project-plugin-manager"
  >
    <div v-if="state.error !== null" class="flex flex-col items-start gap-2" role="alert">
      <p class="max-w-full text-[13px] break-words text-error" data-test="plugins-error">
        {{ state.error }}
      </p>
      <Btn size="sm" data-test="plugins-retry" @click="followed.retry()">{{ texts.tryAgain }}</Btn>
    </div>
    <p v-else-if="state.list === null" class="text-[13px] text-muted" data-test="plugins-loading">
      {{ texts.loadingPlugins }}
    </p>
    <template v-else>
      <p
        v-if="state.list.project === null"
        class="text-[13px] break-words whitespace-pre-line text-error"
        role="alert"
        data-test="project-unknown"
      >
        {{ texts.projectUnknown(state.list.projectError ?? '') }}
      </p>
      <div v-if="plugins.length === 0" class="flex flex-col items-start gap-2">
        <p class="max-w-full text-[13px] break-words text-muted" data-test="no-project-plugins">
          {{ texts.noProjectPlugins(machineNameOf(machine)) }}
        </p>
        <Btn size="sm" data-test="open-plugins" @click="openPlugins(machine)">
          {{ texts.openPlugins }}
        </Btn>
      </div>
      <template v-else>
        <input
          v-model="ui.query"
          type="search"
          class="h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg placeholder:text-muted focus:border-accent focus:outline-none"
          :placeholder="texts.searchPlugins"
          :aria-label="texts.searchPlugins"
          data-test="plugin-search"
        />
        <p
          v-if="shown.length === 0"
          class="text-[13px] break-words text-muted"
          role="status"
          data-test="no-plugins-match"
        >
          {{ texts.noPluginsMatch(wanted) }}
        </p>
        <ul v-else class="divide-y divide-line rounded-lg border border-line">
          <ProjectPluginRow
            v-for="plugin in shown"
            :key="plugin.name"
            :plugin="plugin"
            :agent="state.list.agent"
            :has-project="state.list.project !== null"
            :change="state.changes.get(plugin.name)"
            @change="followed.change(plugin.name, $event)"
          />
        </ul>
      </template>
    </template>
  </div>
</template>
