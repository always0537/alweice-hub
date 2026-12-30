<script setup lang="ts">
// An installed plugin on the plugins page while that is about one project: a switch for each kind of
// agent, and Use default where something is set. What concerns all projects, as updating and
// removing it, is not here.
import { computed, useTemplateRef } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import { contentsText, pluginNotes, type PluginsContext, pluginFacts } from '../../pluginView'
import type { Plugin, PluginProject } from '../../plugins'
import { kindsOf, viewKind } from '../../projectSwitches'
import { texts } from '../../texts'
import InfoTip from '../ui/InfoTip.vue'
import SetForProject from './SetForProject.vue'
import SwitchGrid from './SwitchGrid.vue'

const { plugin, project, context } = defineProps<{
  plugin: Plugin
  project: PluginProject
  context: PluginsContext
}>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const kinds = computed(() => {
  if (!plugin.installed || plugin.removing !== null) return []
  const agents = context.followed.state.list?.agents ?? []
  return kindsOf(agents).map((kind) => viewKind(plugin, kind, project, context))
})
const switches = computed(() =>
  kinds.value.map(({ kind, name, isOn, isSet, busy, hint, canUse }) => ({
    id: kind,
    name,
    isOn,
    busy,
    why: hint,
    offLimits: !canUse,
    mark: isSet ? texts.setForProject(name) : null,
  })),
)
const changed = computed(() => kinds.value.filter(({ isSet }) => isSet))
const hints = computed(() => kinds.value.filter(({ hint }) => hint !== null))
const refused = computed(() => new Set(kinds.value.flatMap(({ refused }) => refused ?? [])))

const about = computed(() => {
  const contents = contentsText(plugin)
  return contents === '' ? pluginNotes(plugin) : [contents, ...pluginNotes(plugin)]
})
const hasMore = computed(
  () => !!plugin.description || about.value.length > 0 || hints.value.length > 0,
)

function set(all: typeof kinds.value, on: boolean | null) {
  for (const { id } of kinds.value) context.projectSwitches.forget(id)
  for (const { id } of all) context.projectSwitches.set(id, on)
}
function turn(kind: string, on: boolean) {
  set(
    kinds.value.filter((one) => one.kind === kind),
    on,
  )
}
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-2 py-2.5 outline-none"
    :aria-label="plugin.name"
    data-test="project-switches"
    :data-name="plugin.name"
  >
    <div
      class="grid items-center gap-x-3 gap-y-2 @min-[640px]:grid-cols-[minmax(0,1fr)_auto]"
    >
      <div class="min-w-0">
        <div class="flex items-center gap-1">
          <p class="min-w-0 text-[14px] font-semibold break-words" data-test="plugin-name">
            {{ plugin.name }}
          </p>
          <InfoTip v-if="hasMore" :label="texts.aboutPlugin(plugin.name)">
            <div class="flex flex-col gap-1.5 break-words">
              <p
                v-if="plugin.description"
                class="whitespace-pre-line text-fg"
                data-test="plugin-description"
              >
                {{ plugin.description }}
              </p>
              <p v-for="line in about" :key="line" data-test="plugin-about">{{ line }}</p>
              <p
                v-for="one in hints"
                :key="one.kind"
                data-test="plugin-kind-hint"
                :data-kind="one.kind"
              >
                {{ one.hint }}
              </p>
            </div>
          </InfoTip>
        </div>
        <p class="text-xs break-words text-muted" data-test="plugin-facts">
          {{ pluginFacts(plugin, context) }}
        </p>
      </div>
      <SwitchGrid
        v-if="kinds.length > 0"
        of="plugin"
        kinds
        :label="texts.pluginAgents(plugin.name)"
        :switches="switches"
        @change="turn"
      />
    </div>
    <p v-if="plugin.removing" class="text-xs text-muted" data-test="plugin-being-removed">
      {{ texts.pluginBeingRemoved }}
    </p>
    <SetForProject
      v-if="changed.length > 0"
      of="plugin"
      :kinds="changed.map(({ name }) => name)"
      @use-default="set(changed, null)"
    />
    <p
      v-for="why in refused"
      :key="why"
      class="text-xs break-words whitespace-pre-line text-error"
      role="alert"
      data-test="plugin-not-saved"
    >
      {{ texts.projectPluginNotSaved(why) }}
    </p>
  </li>
</template>
