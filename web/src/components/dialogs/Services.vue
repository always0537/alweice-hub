<script setup lang="ts">
// Services of Settings (PRD-72): the outside services this Hub is signed in to for its agents, with
// the tools each has. Shown as the services say: none is left out and no name is known here. Laid out
// as Plugins is: a service is turned on and off for the agents of the machine picked here
// (`ui.machine`), for all projects or for one. The sign-ins and the tools are this Hub's whichever that
// is, so a machine that cannot be asked only has no switches.
import { computed, onBeforeUnmount, onMounted, reactive, useId, useTemplateRef } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import { machineOf } from '../../machines'
import { insteadOfPlugins, machineNameOf } from '../../pluginView'
import { pluginsSupport } from '../../plugins'
import { useServiceAgents } from '../../serviceAgents'
import { followServices, refreshServices, servicesState } from '../../services'
import { useSlow } from '../../slow'
import { texts } from '../../texts'
import { ui } from '../../ui'
import Btn from '../ui/Btn.vue'
import InfoTip from '../ui/InfoTip.vue'
import MachinePicker from './MachinePicker.vue'
import ProjectPicker from './ProjectPicker.vue'
import ProjectServiceRow from './ProjectServiceRow.vue'
import ServiceRow from './ServiceRow.vue'

onBeforeUnmount(followServices())
onMounted(refreshServices)

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

// A Hub that takes the services' tools has the agents and projects to list too.
const support = computed(() => pluginsSupport(ui.machine, 'service-tools'))
const { state, retry } = useServiceAgents(() => (support.value === 'ok' ? ui.machine : null))
const agents = computed(() => state.list?.agents ?? [])
const projects = computed(() => state.list?.projects ?? [])
const isSlow = useSlow(
  () => support.value === 'ok' && state.list === null && state.error === null,
)
/** What is said in place of the switches, but for why the agents could not be read. */
const notice = computed(() => {
  // The machines are not read yet.
  if (ui.machine !== 'local' && machineOf(ui.machine) === null) return texts.loading
  if (support.value === 'ok') return isSlow.value ? texts.loading : null
  // Either Hub may be the older one.
  if (support.value === 'incompatible') return insteadOfPlugins(ui.machine, support.value)
  const say = support.value === 'offline' ? texts.servicesOffline : texts.servicesOutdated
  return say(machineNameOf(ui.machine))
})
const projectId = useId()

/** The ids of the services whose tools are shown. */
const open = reactive(new Set<string>())
function toggle(id: string) {
  if (!open.delete(id)) open.add(id)
}

// Of a service that is not shown, as the list was not read, or whose is not known.
const isShown = (id: string) => servicesState.list?.some((s) => s.id === id) ?? false
const isSigningIn = computed(
  () => servicesState.signingIn !== null && !isShown(servicesState.signingIn.service),
)
const problems = computed(() =>
  [...servicesState.problems].flatMap(([id, { text }]) => (isShown(id) ? [] : [text])),
)
</script>

<template>
  <div
    ref="root"
    tabindex="-1"
    class="@container flex flex-col gap-3 outline-none"
    data-test="services"
  >
    <MachinePicker id="services-machine" />
    <div class="flex min-h-8 flex-wrap items-center gap-x-1 gap-y-2">
      <h3 class="text-[15px] font-semibold" data-test="settings-heading">{{ texts.services }}</h3>
      <InfoTip :label="texts.aboutServices">
        <div class="flex flex-col gap-1.5" data-test="services-notes">
          <p>{{ texts.servicesWhen }}</p>
          <p>{{ texts.servicesScope }}</p>
          <p>{{ texts.servicesPerProject }}</p>
        </div>
      </InfoTip>
    </div>
    <p
      v-if="notice !== null"
      class="text-[13px] break-words text-muted"
      role="status"
      data-test="services-notice"
    >
      {{ notice }}
    </p>
    <div v-else-if="state.error !== null" class="flex flex-col items-start gap-2" role="alert">
      <p class="text-[13px] break-words text-error" data-test="services-agents-error">
        {{ texts.couldntLoadServiceAgents(machineNameOf(ui.machine), state.error) }}
      </p>
      <Btn size="sm" data-test="services-agents-retry" @click="retry">{{ texts.tryAgain }}</Btn>
    </div>
    <ProjectPicker
      v-if="projects.length > 0"
      :id="projectId"
      v-model="state.project"
      :projects="projects"
      data-test="services-project"
    />
    <p v-if="isSigningIn" class="text-[13px]" role="status" data-test="services-signing-in">
      {{ texts.signingInToService }}
    </p>
    <p
      v-for="problem in problems"
      :key="problem"
      class="text-[13px] break-words text-error"
      role="alert"
      data-test="services-error"
    >
      {{ problem }}
    </p>
    <p
      v-if="servicesState.loadProblem !== null"
      class="text-[13px] break-words text-error"
      role="alert"
      data-test="services-failed"
    >
      {{ texts.couldntLoadServices(servicesState.loadProblem) }}
    </p>
    <p
      v-else-if="servicesState.list === null"
      class="text-[13px] text-muted"
      data-test="services-loading"
    >
      {{ texts.loadingServices }}
    </p>
    <ul v-if="servicesState.list?.length" class="divide-y divide-line">
      <template v-for="s in servicesState.list" :key="s.id">
        <ProjectServiceRow
          v-if="state.project !== null"
          :service="s"
          :machine="ui.machine"
          :project="state.project"
          :agents="agents"
        />
        <ServiceRow
          v-else
          :service="s"
          :machine="ui.machine"
          :agents="agents"
          :open="open.has(s.id)"
          @toggle="toggle(s.id)"
        />
      </template>
    </ul>
  </div>
</template>
