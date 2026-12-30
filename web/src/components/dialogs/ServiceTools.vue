<script setup lang="ts">
// The tools of a service that only read, or the others (PRD-72), with what agents may do with each,
// and with all of them at once.
import { computed } from 'vue'
import { type ServiceTool, setTools, settingOf, type ToolSetting } from '../../services'
import { texts } from '../../texts'
import ToolSettings from './ToolSettings.vue'

const { service, group, tools } = defineProps<{
  /** Its id. */
  service: string
  group: 'read' | 'write'
  tools: ServiceTool[]
}>()

const common = computed(() => {
  const settings = new Set(tools.map((tool) => settingOf(service, tool)))
  return settings.size === 1 ? [...settings][0]! : null
})
const nameOf = (tool: ServiceTool) => tool.title ?? tool.name

function set(changed: ServiceTool[], setting: ToolSetting) {
  const names = changed.map((tool) => tool.name)
  void setTools(service, names, setting)
}

const row = 'flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 py-2'
</script>

<template>
  <div class="divide-y divide-line" :data-test="`service-tools-${group}`">
    <div :class="row" data-test="tools-all">
      <h5 class="text-[13px] font-medium">{{ texts.toolGroup[group] }}</h5>
      <ToolSettings
        :label="texts.allTools[group]"
        :value="common"
        @change="set(tools, $event)"
      />
    </div>
    <ul class="divide-y divide-line">
      <li v-for="tool in tools" :key="tool.name" :class="row" data-test="service-tool">
        <div class="min-w-0 flex-[1_1_14rem]">
          <p class="text-[13px] wrap-anywhere" data-test="tool-name">{{ nameOf(tool) }}</p>
          <p class="text-xs wrap-anywhere text-muted" data-test="tool-description">
            {{ tool.description }}
          </p>
          <p v-if="tool.unusable" class="text-xs text-error" data-test="tool-unusable">
            {{ texts.toolUnusable[tool.unusable] }}
          </p>
        </div>
        <ToolSettings
          :label="nameOf(tool)"
          :value="settingOf(service, tool)"
          @change="set([tool], $event)"
        />
      </li>
    </ul>
  </div>
</template>
