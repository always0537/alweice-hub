<script setup lang="ts">
// Which project Plugins or Services is about: all of them, or one that has conversations.
import { computed } from 'vue'
import type { PluginProject } from '../../plugins'
import { texts } from '../../texts'
import Select, { type SelectOption } from '../ui/Select.vue'

const { id, projects } = defineProps<{ id: string; projects: PluginProject[] }>()
/** The project's key; `null`: all of them. */
const model = defineModel<string | null>({ required: true })

const ALL = ''
const picked = computed({
  get: () => model.value ?? ALL,
  set: (key) => (model.value = key === ALL ? null : key),
})
const options = computed<SelectOption[]>(() => [
  { id: ALL, label: texts.allProjects },
  ...projects.map(({ key, name, root }) => ({ id: key, label: name, description: root })),
])
</script>

<template>
  <div class="min-w-0" data-test="plugins-project">
    <span :id="`${id}-label`" class="sr-only">{{ texts.pluginsProject }}</span>
    <Select
      :id="id"
      v-model="picked"
      icon="folder"
      :labelledby="`${id}-label`"
      :options="options"
    />
  </div>
</template>
