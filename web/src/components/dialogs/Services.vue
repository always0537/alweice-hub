<script setup lang="ts">
// Services of Settings (PRD-72): the outside services this Hub is signed in to for its agents, with
// the tools each has. Shown as the services say: none is left out and no name is known here. Laid out
// as Plugins is.
import { computed, onMounted, reactive } from 'vue'
import { refreshServices, servicesState } from '../../services'
import { texts } from '../../texts'
import InfoTip from '../ui/InfoTip.vue'
import ServiceRow from './ServiceRow.vue'

onMounted(refreshServices)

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
  <div class="@container flex flex-col gap-3" data-test="services">
    <div class="flex min-h-8 flex-wrap items-center gap-x-1 gap-y-2">
      <h3 class="text-[15px] font-semibold" data-test="settings-heading">{{ texts.services }}</h3>
      <InfoTip :label="texts.aboutServices">
        <div class="flex flex-col gap-1.5" data-test="services-notes">
          <p>{{ texts.servicesWhen }}</p>
          <p>{{ texts.servicesScope }}</p>
        </div>
      </InfoTip>
    </div>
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
      <ServiceRow
        v-for="s in servicesState.list"
        :key="s.id"
        :service="s"
        :open="open.has(s.id)"
        @toggle="toggle(s.id)"
      />
    </ul>
  </div>
</template>
