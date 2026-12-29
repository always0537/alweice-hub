<script setup lang="ts">
// One service of Services (PRD-72): whether it is connected and as whom, and its tools. What the
// service wrote is shown as text only.
import { computed } from 'vue'
import { useNow } from '../../now'
import { type Service, servicesState } from '../../services'
import { texts } from '../../texts'
import { ago } from '../../time'
import Btn from '../ui/Btn.vue'
import ServiceTools from './ServiceTools.vue'

const { service } = defineProps<{ service: Service }>()

const now = useNow(30_000)
const isConnected = computed(() => service.state === 'connected')
const button = computed(() => {
  if (isConnected.value) return texts.disconnectService
  return service.state === 'off' ? texts.connectService : texts.signInAgain
})
const error = computed(() => servicesState.problems.get(service.id) ?? null)
const listProblem = computed(() => {
  const { listProblem: why, listedAt } = service
  if (why === null) return null
  return texts.couldntUpdateTools(why, listedAt === null ? null : ago(listedAt, now.value))
})
const groups = computed(() => [
  { id: 'read' as const, tools: service.tools.filter((t) => t.readOnly) },
  { id: 'write' as const, tools: service.tools.filter((t) => !t.readOnly) },
])
</script>

<template>
  <section
    class="flex flex-col gap-3 rounded-lg border border-line px-3.5 py-3"
    :aria-label="service.name"
    :data-test="`service-${service.id}`"
  >
    <div class="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
      <div class="min-w-0">
        <h4 class="text-[14px] font-medium wrap-anywhere">{{ service.name }}</h4>
        <p class="text-xs wrap-anywhere text-muted">{{ service.about }}</p>
      </div>
      <Btn size="sm" data-test="service-button">{{ button }}</Btn>
    </div>
    <div v-if="service.state !== 'off'" class="flex flex-col gap-0.5 text-[13px] wrap-anywhere">
      <p v-if="isConnected" data-test="service-state">{{ texts.serviceConnected }}</p>
      <p v-if="service.account !== null" class="text-muted" data-test="service-account">
        {{ texts.signedInAs(service.account) }}
      </p>
      <p v-if="service.sites.length > 0" class="text-muted" data-test="service-sites">
        {{ texts.serviceSites(service.sites) }}
      </p>
    </div>
    <p
      v-if="service.problem !== null"
      class="text-[13px] wrap-anywhere text-error"
      data-test="service-problem"
    >
      {{ service.problem }}
    </p>
    <p
      v-if="error !== null"
      class="text-[13px] wrap-anywhere text-error"
      role="alert"
      data-test="service-error"
    >
      {{ error }}
    </p>
    <p
      v-if="listProblem !== null"
      class="text-[13px] wrap-anywhere text-error"
      data-test="service-list-problem"
    >
      {{ listProblem }}
    </p>
    <template v-for="{ id, tools } in groups" :key="id">
      <ServiceTools v-if="tools.length > 0" :service="service.id" :group="id" :tools="tools" />
    </template>
  </section>
</template>
