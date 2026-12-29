<script setup lang="ts">
// The plugins of one machine, read for as long as this is mounted, in three tabs: those the Hub has,
// those it could have, and those the agents have beside them. The first two are the Hub's own and are
// there at once; nothing in them waits for an agent. The page is about all projects, or about one: then
// the first tab has that project's switches, and the last one the project's own plugins too.
//
// Which of the first two a plugin is in is settled when it is first read, and again only when the user
// goes to another tab or project: a row must not move away under the pointer when what it is about gets
// installed or removed, or when the list is read again (PRD-53, PRD-63). What a later reading adds goes
// to the end. The tabs stay mounted, so that what goes on in a row is not lost while another one shows.
import { computed, nextTick, onBeforeUnmount, ref, useId, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import { machineOf } from '../../machines'
import {
  canUpdate,
  isAutoUpdateOutdated,
  isChange,
  isUnfinished,
  jobsOf,
  keyOf,
  marketplaceNameOf,
  type PluginsContext,
  useAgentRequests,
  usePluginMoves,
  usePluginUpdates,
} from '../../pluginView'
import { usePluginTurns } from '../../pluginTurns'
import { checkPlugins, followPlugins, type Plugin } from '../../plugins'
import { projectPluginsSupport } from '../../projectPlugins'
import { useProjectSwitches } from '../../projectSwitches'
import { tabAfter } from '../../tabKeys'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import InfoTip from '../ui/InfoTip.vue'
import AddMarketplace from './AddMarketplace.vue'
import MarketplaceRow from './MarketplaceRow.vue'
import OutsideAgents from './OutsideAgents.vue'
import PluginOutside, { type OutsideView } from './PluginOutside.vue'
import PluginRow from './PluginRow.vue'
import ProjectPicker from './ProjectPicker.vue'
import ProjectProblems from './ProjectProblems.vue'
import ProjectSwitchRow from './ProjectSwitchRow.vue'

const { machine, machineName } = defineProps<{ machine: MachineId; machineName: string }>()
/** The heading. */
defineSlots<{ default(): unknown }>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

// Another machine mounts another one of these.
const followed = followPlugins(machine)
const state = followed.state
const updates = usePluginUpdates(() => context.value)
const turns = usePluginTurns(() => context.value, followed)
onBeforeUnmount(turns.stop)
const settles = useAgentRequests(() => context.value, followed)
const moves = usePluginMoves(() => context.value, followed)
const projectSwitches = useProjectSwitches(machine, followed)
const context = computed<PluginsContext>(() => ({
  machine,
  machineName,
  followed,
  updates,
  turns,
  settles,
  moves,
  projectSwitches,
  showOutside,
}))

// Nothing waits for it, and what is here can be used without it.
void checkPlugins(machine).catch(() => {})

const isLoading = computed(() => state.list === null && state.error === null)
/** Not said at once: it is there before it could be read. */
const isSlow = ref(false)
const SLOW_MS = 300
let slow: ReturnType<typeof setTimeout> | undefined
watch(
  isLoading,
  (is) => {
    clearTimeout(slow)
    isSlow.value = false
    if (is) slow = setTimeout(() => (isSlow.value = true), SLOW_MS)
  },
  { immediate: true },
)
onBeforeUnmount(() => clearTimeout(slow))

const areMarketsOpen = ref(false)
// Without one there is nothing else to do here.
watch(
  () => state.list !== null,
  () => (areMarketsOpen.value = state.list?.marketplaces.length === 0),
  { once: true },
)
/** Something is wrong with one, which is said where they are. */
const hasMarketProblem = computed(
  () =>
    state.list?.git === false ||
    state.list?.marketplaces.some(({ error }) => error !== null) ||
    state.checks.some(({ error }) => error !== null) ||
    state.jobs.some(
      ({ kind, state }) => state === 'failed' && (kind === 'refresh' || kind === 'add_marketplace'),
    ),
)

type Side = 'installed' | 'not-installed'
type Tab = Side | 'outside'
const SIDES: Side[] = ['installed', 'not-installed']
const TABS: Tab[] = [...SIDES, 'outside']
const sideOf = (plugin: Plugin): Side => (plugin.installed ? 'installed' : 'not-installed')

const tab = ref<Tab>('installed')
/** The side each plugin is on, by its key, in the order they are shown. */
const sides = ref(new Map<string, Side>())
watch(
  () => state.list,
  (list) => {
    for (const plugin of list?.plugins ?? []) {
      const key = keyOf(plugin)
      if (!sides.value.has(key)) sides.value.set(key, sideOf(plugin))
    }
  },
)

function settleSides() {
  for (const { key, plugin } of plugins.value) sides.value.set(key, sideOf(plugin))
}
function show(to: Tab) {
  if (to === tab.value) return
  settleSides()
  tab.value = to
}

const projects = computed(() => state.list?.projects ?? [])
/** The one the page is about; `null`: all of them. */
const project = computed(() => projects.value.find(({ key }) => key === state.project) ?? null)
const projectKey = computed({
  get: () => state.project,
  set(key) {
    settleSides()
    followed.choose(key)
  },
})

const id = useId()
const tabId = (tab: Tab) => `${id}-tab-${tab}`
const panelId = (tab: Tab) => `${id}-panel-${tab}`
const tabEls = useTemplateRef<HTMLElement[]>('tabs')

function onTabKey(e: KeyboardEvent) {
  const to = tabAfter(e, TABS, tab.value)
  if (to === undefined) return
  show(to)
  tabEls.value?.find((el) => el.id === tabId(to))?.focus({ preventScroll: true })
}

/** The agent whose plugins show in the last tab, by its id; the first one at first. */
const outsideAgent = ref<string | null>(null)
const agentsEl = useTemplateRef('agents')
async function showOutside(agent: string) {
  show('outside')
  outsideAgent.value = agent
  await nextTick()
  agentsEl.value?.focusTab(agent)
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
      return canUpdate(plugin) && plugin.removing === null && !isChanging
    }),
)

const query = ref('')
const wanted = computed(() => query.value.trim())
const isFound = (...words: (string | null)[]) =>
  words.some((text) => text?.toLowerCase().includes(wanted.value.toLowerCase()))

const panels = computed(() =>
  SIDES.map((side) => {
    const shown = plugins.value.filter(
      (one) =>
        one.side === side &&
        isFound(
          one.plugin.name,
          one.plugin.description,
          marketplaceNameOf(one.plugin, context.value),
        ),
    )
    return { side, plugins: shown, nothing: shown.length === 0 ? whyNothing(side) : null }
  }),
)
function whyNothing(side: Side): string | null {
  if (wanted.value !== '' && hasAny.value) return texts.noPluginsMatch(wanted.value)
  if (side === 'installed') return texts.noPluginsInstalled
  return plugins.value.length === 0 ? null : texts.everyPluginInstalled
}

const outsides = computed<OutsideView[]>(() =>
  (state.list?.agents ?? []).map((agent) => {
    const outside = agent.available ? state.outside.get(agent.id) : undefined
    const all = outside?.read?.plugins ?? []
    const found = all.filter((one) =>
      isFound(one.name, one.marketplace ?? texts.unknownMarketplace),
    )
    return { agent, outside, found }
  }),
)
const outsideShown = computed(
  () => outsides.value.find(({ agent }) => agent.id === outsideAgent.value) ?? outsides.value[0],
)
const hasAny = computed(
  () =>
    plugins.value.length > 0 ||
    outsides.value.some(({ outside }) => (outside?.read?.plugins.length ?? 0) > 0),
)

const labels = computed<Record<Tab, string>>(() => {
  const count = (side: Side) =>
    state.list === null
      ? null
      : panels.value.find((panel) => panel.side === side)!.plugins.length
  // An agent that cannot be asked is not waited for.
  const isAllRead = outsides.value.every(
    ({ agent, outside }) => !agent.available || (outside?.read && !outside.isPartial),
  )
  const found = outsides.value.reduce((sum, one) => sum + one.found.length, 0)
  return {
    installed: texts.installedPlugins(count('installed')),
    'not-installed': texts.notInstalledPlugins(count('not-installed')),
    outside: texts.outsidePlugins(state.list !== null && isAllRead ? found : null),
  }
})

/** For a Hub that does not say it cannot do this, but does not know the route. */
const outdated = computed(() =>
  state.outdated
    ? texts.pluginsOutdated(
        machineName,
        machineOf(machine)?.remoteVersion ?? texts.versionUnknown,
      )
    : null,
)
</script>

<template>
  <template v-if="outdated">
    <slot />
    <p class="text-[13px] break-words text-muted" data-test="plugins-outdated">{{ outdated }}</p>
  </template>
  <div
    v-else
    ref="root"
    tabindex="-1"
    class="@container flex flex-col gap-3 outline-none"
    data-test="plugin-manager"
  >
    <div class="flex min-h-8 flex-wrap items-center gap-x-1 gap-y-2">
      <slot />
      <InfoTip :label="texts.aboutPlugins">
        <div class="flex flex-col gap-1.5">
          <p data-test="plugins-trust">{{ texts.pluginsTrust }}</p>
          <p data-test="plugins-when">{{ texts.pluginsWhen }}</p>
          <p v-if="projectPluginsSupport(machine) === 'ok'" data-test="plugins-per-project">
            {{ projects.length > 0 ? texts.pluginsPerProject : texts.pluginsPerProjectTyped }}
          </p>
        </div>
      </InfoTip>
      <Btn
        class="ml-auto"
        size="sm"
        :aria-expanded="areMarketsOpen"
        :aria-controls="`${id}-marketplaces`"
        data-test="marketplaces-button"
        @click="areMarketsOpen = !areMarketsOpen"
      >
        {{ texts.marketplaces(state.list?.marketplaces.length ?? null) }}
        <span
          v-if="hasMarketProblem"
          class="inline-flex items-center gap-1 text-error"
          data-test="marketplaces-problem"
        >
          <Icon name="alert" :size="14" />
          {{ texts.marketplaceProblem }}
        </span>
      </Btn>
    </div>
    <p
      v-if="isAutoUpdateOutdated(machine)"
      class="text-[13px] break-words text-muted"
      data-test="auto-update-outdated"
    >
      {{ texts.autoUpdateOutdated(machineName) }}
    </p>
    <div
      v-show="areMarketsOpen"
      :id="`${id}-marketplaces`"
      role="group"
      :aria-label="texts.marketplaces(null)"
      class="flex flex-col gap-3 rounded-lg border border-line bg-bg p-3"
      data-test="marketplaces"
    >
      <ul v-if="state.list?.marketplaces.length" class="divide-y divide-line">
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
      <AddMarketplace :context="context" />
    </div>

    <div v-if="projects.length > 0" class="flex items-center gap-2">
      <ProjectPicker
        :id="`${id}-project`"
        v-model="projectKey"
        class="flex-1"
        :projects="projects"
      />
      <ProjectProblems v-if="project" :key="project.key" :project="project" :context="context" />
    </div>

    <div
      role="tablist"
      :aria-label="texts.plugins"
      class="flex flex-wrap gap-x-1 border-b border-line @max-[340px]:gap-x-0"
      @keydown="onTabKey"
    >
      <button
        v-for="one in TABS"
        :id="tabId(one)"
        :key="one"
        ref="tabs"
        type="button"
        role="tab"
        class="-mb-px min-h-9 cursor-pointer border-b-2 px-3 text-[13px] font-medium focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset @max-[340px]:px-1 @max-[340px]:text-xs"
        :class="
          tab === one ? 'border-accent text-fg' : 'border-transparent text-muted hover:text-fg'
        "
        :aria-selected="tab === one"
        :aria-controls="panelId(one)"
        :tabindex="tab === one ? 0 : -1"
        :data-test="`plugins-tab-${one}`"
        @click="show(one)"
      >
        {{ labels[one] }}
      </button>
    </div>

    <div v-if="state.error !== null" class="flex flex-col items-start gap-2" role="alert">
      <p class="text-[13px] break-words text-error" data-test="plugins-error">{{ state.error }}</p>
      <Btn size="sm" data-test="plugins-retry" @click="followed.retry()">{{ texts.tryAgain }}</Btn>
    </div>
    <p
      v-else-if="isLoading && isSlow"
      class="text-[13px] text-muted"
      role="status"
      data-test="plugins-loading"
    >
      {{ texts.loadingPlugins }}
    </p>

    <template v-if="state.list !== null">
      <OutsideAgents
        v-if="outsideShown"
        v-show="tab === 'outside'"
        ref="agents"
        :views="outsides"
        :shown="outsideShown"
        :panel="panelId('outside')"
        @show="outsideAgent = $event"
      />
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
          v-if="tab === 'installed' && project === null && updatable.length > 1"
          data-test="plugin-update-all"
          @click="updates.ask(updatable)"
        >
          {{ texts.updateAllPlugins(updatable.length) }}
        </Btn>
      </div>
      <div
        v-for="panel in panels"
        v-show="tab === panel.side"
        :id="panelId(panel.side)"
        :key="panel.side"
        role="tabpanel"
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
        <ul v-if="panel.plugins.length > 0" class="divide-y divide-line">
          <template v-if="project !== null && panel.side === 'installed'">
            <ProjectSwitchRow
              v-for="{ key, plugin } in panel.plugins"
              :key="key"
              :plugin="plugin"
              :project="project"
              :context="context"
            />
          </template>
          <template v-else>
            <PluginRow
              v-for="{ key, plugin } in panel.plugins"
              :key="key"
              :plugin="plugin"
              :context="context"
            />
          </template>
        </ul>
      </div>
      <div
        v-show="tab === 'outside'"
        :id="panelId('outside')"
        role="tabpanel"
        :aria-labelledby="tabId('outside')"
        data-test="plugins-panel-outside"
      >
        <PluginOutside
          v-if="outsideShown"
          :view="outsideShown"
          :query="wanted"
          :context="context"
          @lost-focus="agentsEl?.focusTab(outsideShown!.agent.id)"
        />
        <p v-else class="text-[13px] text-muted" data-test="outside-no-agents">
          {{ texts.pluginsNeedAgent }}
        </p>
      </div>
    </template>
  </div>
</template>
