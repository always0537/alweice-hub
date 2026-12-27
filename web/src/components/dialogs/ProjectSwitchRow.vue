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
import Btn from '../ui/Btn.vue'
import InfoTip from '../ui/InfoTip.vue'
import ToggleChip from '../ui/ToggleChip.vue'

const { plugin, project, context } = defineProps<{
  plugin: Plugin
  project: PluginProject
  context: PluginsContext
}>()

const PER_LINE = 3

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const kinds = computed(() => {
  if (!plugin.installed || plugin.removing !== null) return []
  const agents = context.followed.state.list?.agents ?? []
  return kindsOf(agents).map((kind) => viewKind(plugin, kind, project, context))
})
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
      <ul
        v-if="kinds.length > 0"
        :aria-label="texts.pluginAgents(plugin.name)"
        class="grid grid-cols-[repeat(auto-fit,minmax(min(100%,112px),1fr))] gap-1.5 @min-[341px]:grid-cols-[repeat(auto-fit,minmax(132px,1fr))] @min-[640px]:grid-cols-[repeat(var(--columns),156px)]"
        :style="{ '--columns': Math.min(kinds.length, PER_LINE) }"
        data-test="plugin-kinds"
      >
        <li
          v-for="one in kinds"
          :key="one.kind"
          class="flex min-w-0"
          data-test="plugin-kind"
          :data-kind="one.kind"
        >
          <ToggleChip
            class="w-full px-2! @max-[340px]:gap-1 @max-[340px]:text-xs"
            :on="one.isOn"
            :label="one.name"
            :marked="one.isSet ? texts.setForProject(one.name) : null"
            :why="one.hint"
            :busy="one.busy"
            :off-limits="!one.canUse"
            turns-on
            @change="set([one], $event)"
          />
        </li>
      </ul>
    </div>
    <p v-if="plugin.removing" class="text-xs text-muted" data-test="plugin-being-removed">
      {{ texts.pluginBeingRemoved }}
    </p>
    <div
      v-if="changed.length > 0"
      class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-xs text-muted"
    >
      <p class="min-w-0 break-words" data-test="plugin-set">
        {{ texts.setForThisProject(changed.map(({ name }) => name)) }}
      </p>
      <Btn
        class="ml-auto"
        size="sm"
        variant="quiet"
        data-test="plugin-use-default"
        @click="set(changed, null)"
      >
        {{ texts.projectPluginUseDefault }}
      </Btn>
    </div>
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
