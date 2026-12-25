<script setup lang="ts">
// The marketplaces and plugins of one machine, read for as long as this is mounted.
//
// Which plugins come first, the installed ones, is settled by the first reading: a row must not
// move away under the pointer when what it is about gets installed, or when the list is read again
// (PRD-53). What a later reading adds goes to the end.
import { computed, onBeforeUnmount, ref, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import { machineOf } from '../../machines'
import {
  canUpdate,
  isChange,
  isSameName,
  isUnfinished,
  jobsOf,
  keyOf,
  type PluginsContext,
  usePluginUpdates,
  whyOutside,
} from '../../pluginView'
import { checkPlugins, followPlugins, pluginsSupport } from '../../plugins'
import { projectPluginsSupport } from '../../projectPlugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import AddMarketplace from './AddMarketplace.vue'
import MarketplaceRow from './MarketplaceRow.vue'
import PluginRow from './PluginRow.vue'

const { machine, machineName } = defineProps<{ machine: MachineId; machineName: string }>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

// Another machine mounts another one of these.
const followed = followPlugins(machine)
onBeforeUnmount(followed.stop)
const state = followed.state
const updatesSupport = computed(() => pluginsSupport(machine, 'plugin-updates'))
const updates = usePluginUpdates(() => context.value)
const context = computed<PluginsContext>(() => ({
  machine,
  machineName,
  followed,
  hasUpdates: updatesSupport.value === 'ok',
  updates,
}))

// Nothing waits for it, and what is here can be used without it.
if (updatesSupport.value === 'ok') void checkPlugins(machine).catch(() => {})

const order = ref<string[]>([])
let isSettled = false
watch(
  () => state.list,
  (list) => {
    if (list === null) return
    const known = new Set(order.value)
    const fresh = list.plugins.filter((plugin) => !known.has(keyOf(plugin)))
    const sorted = isSettled
      ? fresh
      : [...fresh.filter((p) => p.installed), ...fresh.filter((p) => !p.installed)]
    isSettled = true
    order.value = [...order.value, ...sorted.map(keyOf)]
  },
)
const plugins = computed(() => {
  const byKey = new Map(state.list?.plugins.map((plugin) => [keyOf(plugin), plugin]))
  return order.value.flatMap((key) => {
    const plugin = byKey.get(key)
    return plugin ? [{ key, plugin }] : []
  })
})

/** Those to update, also where a search hides them, but for the ones that are being changed. */
const updatable = computed(() =>
  plugins.value
    .map(({ plugin }) => plugin)
    .filter((plugin) => {
      const isChanging =
        updates.asking.has(keyOf(plugin)) ||
        jobsOf(context.value, plugin).some((job) => isChange(job.kind) && isUnfinished(job))
      return canUpdate(plugin) && !isChanging
    }),
)

/** What agents have that no row above is about. */
const outside = computed(() => {
  const list = state.list
  if (list === null) return []
  return list.outside
    .filter((found) => !list.plugins.some((plugin) => isSameName(plugin.name, found.name)))
    .map((found) => ({
      ...found,
      agentName: list.agents.find((agent) => agent.id === found.agent)?.name ?? '',
      why: whyOutside(found, context.value),
    }))
})

const query = ref('')
const wanted = computed(() => query.value.trim())
const isFound = (...words: (string | null)[]) =>
  words.some((text) => text?.toLowerCase().includes(wanted.value.toLowerCase()))
const shownPlugins = computed(() =>
  plugins.value.filter(({ plugin }) => isFound(plugin.name, plugin.description)),
)
const shownOutside = computed(() => outside.value.filter((found) => isFound(found.name)))
const hasAny = computed(() => plugins.value.length > 0 || outside.value.length > 0)
const nothingFound = computed(
  () => hasAny.value && shownPlugins.value.length === 0 && shownOutside.value.length === 0,
)

/** For a Hub that does not say it cannot do this, but does not know the route. */
const outdated = computed(() =>
  state.outdated
    ? texts.pluginsOutdated(
        machineName,
        machineOf(machine)?.remoteVersion ?? texts.versionUnknown,
      )
    : null,
)

const box = 'divide-y divide-line rounded-lg border border-line'
</script>

<template>
  <p v-if="outdated" class="text-[13px] break-words text-muted" data-test="plugins-outdated">
    {{ outdated }}
  </p>
  <div
    v-else
    ref="root"
    tabindex="-1"
    class="flex flex-col gap-3 outline-none"
    data-test="plugin-manager"
  >
    <AddMarketplace :context="context" />
    <ul v-if="state.list?.marketplaces.length" :class="box">
      <MarketplaceRow
        v-for="marketplace in state.list.marketplaces"
        :key="marketplace.id"
        :marketplace="marketplace"
        :context="context"
      />
    </ul>
    <p v-else-if="state.list" class="text-[13px] text-muted" data-test="no-marketplaces">
      {{ texts.noMarketplaces }}
    </p>
    <div class="flex flex-col gap-1 text-xs text-fg-2">
      <p data-test="plugins-trust">{{ texts.pluginsTrust }}</p>
      <p data-test="plugins-when">{{ texts.pluginsWhen }}</p>
      <p v-if="projectPluginsSupport(machine) === 'ok'" data-test="plugins-per-project">
        {{ texts.pluginsPerProject }}
      </p>
      <p
        v-if="updatesSupport === 'outdated'"
        class="break-words"
        data-test="plugins-need-newer-hub"
      >
        {{ texts.pluginsNeedNewerHub(machineName) }}
      </p>
    </div>

    <div v-if="state.error !== null" class="flex flex-col items-start gap-2" role="alert">
      <p class="text-[13px] break-words text-error" data-test="plugins-error">{{ state.error }}</p>
      <Btn size="sm" data-test="plugins-retry" @click="followed.retry()">{{ texts.tryAgain }}</Btn>
    </div>
    <p v-else-if="state.list === null" class="text-[13px] text-muted" data-test="plugins-loading">
      {{ texts.loadingPlugins }}
    </p>

    <div v-if="hasAny" class="flex flex-wrap gap-1.5">
      <input
        v-model="query"
        type="search"
        class="h-8 min-w-44 flex-1 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg placeholder:text-muted focus:border-accent focus:outline-none"
        :placeholder="texts.searchPlugins"
        :aria-label="texts.searchPlugins"
        data-test="plugin-search"
      />
      <Btn
        v-if="updatable.length > 1"
        data-test="plugin-update-all"
        @click="updates.ask(updatable)"
      >
        {{ texts.updateAllPlugins(updatable.length) }}
      </Btn>
    </div>
    <p
      v-if="nothingFound"
      class="text-[13px] break-words text-muted"
      role="status"
      data-test="no-plugins-match"
    >
      {{ texts.noPluginsMatch(wanted) }}
    </p>
    <ul v-if="shownPlugins.length > 0" :class="box">
      <PluginRow
        v-for="{ key, plugin } in shownPlugins"
        :key="key"
        :plugin="plugin"
        :context="context"
      />
    </ul>
    <ul v-if="shownOutside.length > 0" :class="box">
      <li
        v-for="(found, i) in shownOutside"
        :key="i"
        class="px-3.5 py-2.5"
        data-test="outside-plugin"
      >
        <p class="text-[14px] font-medium break-words">{{ found.name }}</p>
        <p class="flex flex-wrap gap-x-1 text-xs text-muted">
          <span class="min-w-0 break-words">{{ found.agentName }}</span>
          <template v-if="found.version">
            <span aria-hidden="true">·</span>
            <span class="min-w-0 break-words">{{ found.version }}</span>
          </template>
          <span aria-hidden="true">·</span>
          <span>{{ texts.pluginOutside }}</span>
          <span aria-hidden="true">·</span>
          <span data-test="outside-state">{{ found.enabled ? texts.pluginOn : texts.pluginOff }}</span>
        </p>
        <p v-if="found.why" class="text-xs break-words text-fg-2" data-test="outside-why">
          {{ found.why }}
        </p>
      </li>
    </ul>
  </div>
</template>
