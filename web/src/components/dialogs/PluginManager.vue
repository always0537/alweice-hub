<script setup lang="ts">
// The marketplaces and plugins of one machine, read for as long as this is mounted: what is there
// already in one tab, what can be installed in another.
//
// Which tab a plugin is in is settled when it is first read, and again only when the user goes to
// another tab: a row must not move away under the pointer when what it is about gets installed or
// removed, or when the list is read again (PRD-53, PRD-63). What a later reading adds goes to the
// end. Both tabs stay mounted, so that what goes on in a row is not lost while the other one shows.
import { computed, onBeforeUnmount, ref, useId, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import { machineOf } from '../../machines'
import {
  canUpdate,
  isChange,
  isSameName,
  isThere,
  isUnfinished,
  jobsOf,
  keyOf,
  marketplaceNameOf,
  type PluginsContext,
  useAgentRequests,
  usePluginUpdates,
  whyOutside,
} from '../../pluginView'
import { usePluginTurns } from '../../pluginTurns'
import { checkPlugins, followPlugins, type Plugin, pluginsSupport } from '../../plugins'
import { projectPluginsSupport } from '../../projectPlugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import AddMarketplace from './AddMarketplace.vue'
import MarketplaceRow from './MarketplaceRow.vue'
import MarketplaceTag from './MarketplaceTag.vue'
import PluginRow from './PluginRow.vue'

const { machine, machineName } = defineProps<{ machine: MachineId; machineName: string }>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

// Another machine mounts another one of these.
const followed = followPlugins(machine)
const state = followed.state
const updatesSupport = computed(() => pluginsSupport(machine, 'plugin-updates'))
const updates = usePluginUpdates(() => context.value)
const turns = usePluginTurns(() => context.value, followed)
onBeforeUnmount(turns.stop)
const settles = useAgentRequests(() => context.value, followed)
const context = computed<PluginsContext>(() => ({
  machine,
  machineName,
  followed,
  hasUpdates: updatesSupport.value === 'ok',
  updates,
  turns,
  settles,
}))

// Nothing waits for it, and what is here can be used without it.
if (updatesSupport.value === 'ok') void checkPlugins(machine).catch(() => {})

type Side = 'installed' | 'not-installed'
const SIDES: Side[] = ['installed', 'not-installed']
const sideOf = (plugin: Plugin): Side => (isThere(plugin) ? 'installed' : 'not-installed')

const tab = ref<Side>('installed')
/** The side each plugin is on, by its key, in the order they are shown. */
const sides = ref(new Map<string, Side>())
let isRead = false
watch(
  () => state.list,
  (list) => {
    if (list === null) return
    // The Hub's own come first, but not above what is shown already.
    const isFirst = (plugin: Plugin) => !isRead && plugin.installed
    const inOrder = [
      ...list.plugins.filter(isFirst),
      ...list.plugins.filter((plugin) => !isFirst(plugin)),
    ]
    for (const plugin of inOrder) {
      const key = keyOf(plugin)
      if (!sides.value.has(key)) sides.value.set(key, sideOf(plugin))
    }
    if (isRead) return
    isRead = true
    const hasAnything = outside.value.length > 0 || list.plugins.some(isThere)
    tab.value = hasAnything ? 'installed' : 'not-installed'
  },
)

function show(side: Side) {
  if (side === tab.value) return
  for (const { key, plugin } of plugins.value) sides.value.set(key, sideOf(plugin))
  tab.value = side
}

const id = useId()
const tabId = (side: Side) => `${id}-tab-${side}`
const panelId = (side: Side) => `${id}-panel-${side}`
const tabEls = useTemplateRef<HTMLElement[]>('tabs')

function onTabKey(e: KeyboardEvent) {
  // Alt and an arrow is the browser's own Back.
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
  const other = SIDES.find((side) => side !== tab.value)!
  const to = { ArrowLeft: other, ArrowRight: other, Home: SIDES[0]!, End: SIDES[1]! }[e.key]
  if (to === undefined) return
  e.preventDefault()
  show(to)
  tabEls.value?.find((el) => el.id === tabId(to))?.focus({ preventScroll: true })
}

const plugins = computed(() => {
  const byKey = new Map(state.list?.plugins.map((plugin) => [keyOf(plugin), plugin]))
  return [...sides.value].flatMap(([key, side]) => {
    const plugin = byKey.get(key)
    return plugin ? [{ key, plugin, side }] : []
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
      from: found.marketplace ?? texts.unknownMarketplace,
      agentName: list.agents.find((agent) => agent.id === found.agent)?.name ?? '',
      why: whyOutside(found, context.value),
    }))
})

const query = ref('')
const wanted = computed(() => query.value.trim())
const isFound = (...words: (string | null)[]) =>
  words.some((text) => text?.toLowerCase().includes(wanted.value.toLowerCase()))
const shownPlugins = computed(() =>
  plugins.value.filter(({ plugin }) =>
    isFound(plugin.name, plugin.description, marketplaceNameOf(plugin, context.value)),
  ),
)
const shownOutside = computed(() =>
  outside.value.filter((found) => isFound(found.name, found.from)),
)
const hasAny = computed(() => plugins.value.length > 0 || outside.value.length > 0)

const panels = computed(() =>
  SIDES.map((side) => {
    const isInstalled = side === 'installed'
    const plugins = shownPlugins.value.filter((shown) => shown.side === side)
    const outside = isInstalled ? shownOutside.value : []
    const count = plugins.length + outside.length
    return {
      side,
      plugins,
      outside,
      count,
      label: isInstalled ? texts.installedPlugins(count) : texts.notInstalledPlugins(count),
      nothing: count === 0 ? whyNothing(isInstalled) : null,
    }
  }),
)
function whyNothing(isInstalled: boolean): string | null {
  if (wanted.value !== '') return texts.noPluginsMatch(wanted.value)
  if (plugins.value.length === 0) return null
  return isInstalled ? texts.noPluginsInstalled : texts.everyPluginInstalled
}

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
        v-if="tab === 'installed' && updatable.length > 1"
        data-test="plugin-update-all"
        @click="updates.ask(updatable)"
      >
        {{ texts.updateAllPlugins(updatable.length) }}
      </Btn>
    </div>
    <div
      v-if="hasAny"
      role="tablist"
      :aria-label="texts.plugins"
      class="flex flex-wrap gap-x-1 border-b border-line"
      @keydown="onTabKey"
    >
      <button
        v-for="{ side, label } in panels"
        :id="tabId(side)"
        :key="side"
        ref="tabs"
        type="button"
        role="tab"
        class="-mb-px min-h-9 cursor-pointer border-b-2 px-3 text-[13px] font-medium focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
        :class="
          tab === side ? 'border-accent text-fg' : 'border-transparent text-muted hover:text-fg'
        "
        :aria-selected="tab === side"
        :aria-controls="panelId(side)"
        :tabindex="tab === side ? 0 : -1"
        :data-test="`plugins-tab-${side}`"
        @click="show(side)"
      >
        {{ label }}
      </button>
    </div>
    <div
      v-for="panel in hasAny ? panels : []"
      v-show="tab === panel.side"
      :id="panelId(panel.side)"
      :key="panel.side"
      role="tabpanel"
      class="flex flex-col gap-3"
      :aria-labelledby="tabId(panel.side)"
      :data-test="`plugins-panel-${panel.side}`"
    >
      <p
        v-if="panel.nothing"
        class="text-[13px] break-words text-muted"
        role="status"
        :data-test="wanted === '' ? 'no-plugins-here' : 'no-plugins-match'"
      >
        {{ panel.nothing }}
      </p>
      <ul v-if="panel.plugins.length > 0" :class="box">
        <PluginRow
          v-for="{ key, plugin } in panel.plugins"
          :key="key"
          :plugin="plugin"
          :context="context"
        />
      </ul>
      <ul v-if="panel.outside.length > 0" :class="box">
        <li
          v-for="(found, i) in panel.outside"
          :key="i"
          class="px-3.5 py-2.5"
          data-test="outside-plugin"
        >
          <div class="flex flex-wrap items-baseline gap-x-2 gap-y-1">
            <p class="min-w-0 text-[14px] font-medium break-words">{{ found.name }}</p>
            <MarketplaceTag :name="found.from" />
          </div>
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
          <p v-if="found.why" class="text-xs break-words text-fg-2" data-test="plugin-not-moved">
            {{ found.why }}
          </p>
        </li>
      </ul>
    </div>
  </div>
</template>
