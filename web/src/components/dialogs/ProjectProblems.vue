<script setup lang="ts">
// Why the agents' CLIs, started in a project by themselves, can use other plugins than are set for it
// here: beside the picker, for as long as there is something to say.
import { computed } from 'vue'
import type { PluginProject } from '../../plugins'
import type { PluginsContext } from '../../pluginView'
import { kindsOf } from '../../projectSwitches'
import { texts } from '../../texts'
import InfoTip from '../ui/InfoTip.vue'

const { project, context } = defineProps<{ project: PluginProject; context: PluginsContext }>()

const lines = computed(() => {
  const kinds = kindsOf(context.followed.state.list?.agents ?? [])
  const all = kinds.flatMap(({ kind, name }) =>
    context.projectSwitches
      .problemsOf(project, kind)
      .map((code) => texts.ofAgent(name, texts.projectProblem(code))),
  )
  // Codes nobody knows here are all said in the same words.
  return [...new Set(all)]
})
</script>

<template>
  <InfoTip v-if="lines.length > 0" :label="texts.projectProblems" caution>
    <div class="flex flex-col gap-1.5 break-words" data-test="project-problems">
      <p v-for="line in lines" :key="line" data-test="project-problem">{{ line }}</p>
      <p data-test="project-problems-here">{{ texts.projectProblemsHere }}</p>
    </div>
  </InfoTip>
</template>
