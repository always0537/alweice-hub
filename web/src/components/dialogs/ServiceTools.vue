<script setup lang="ts">
// The tools of a service that only read, or the others (PRD-72).
import type { ServiceTool } from '../../services'
import { texts } from '../../texts'

const { group, tools } = defineProps<{ group: 'read' | 'write'; tools: ServiceTool[] }>()
</script>

<template>
  <div :data-test="`service-tools-${group}`">
    <h5 class="text-[13px] font-medium">{{ texts.toolGroup[group] }}</h5>
    <ul class="divide-y divide-line">
      <li v-for="tool in tools" :key="tool.name" class="py-2" data-test="service-tool">
        <p class="text-[13px] wrap-anywhere" data-test="tool-name">{{ tool.title ?? tool.name }}</p>
        <p class="text-xs wrap-anywhere text-muted" data-test="tool-description">
          {{ tool.description }}
        </p>
        <p v-if="tool.unusable" class="text-xs text-error" data-test="tool-unusable">
          {{ texts.toolUnusable[tool.unusable] }}
        </p>
      </li>
    </ul>
  </div>
</template>
