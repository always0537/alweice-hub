<script setup lang="ts">
// One service of Services (PRD-72): whether it is connected and as whom, signing in and out, and its
// tools. What the service wrote is shown as text only.
import { computed } from 'vue'
import { useNow } from '../../now'
import {
  browser,
  connectService,
  disconnectService,
  type Service,
  servicesState,
} from '../../services'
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
const isSigningIn = computed(() => servicesState.signingIn?.service === service.id)
const error = computed(() => servicesState.problems.get(service.id)?.text ?? null)
// Said before Connect is pressed: a service that refuses the address does not send the browser back.
const origin = browser.origin()
const isLocal = ['localhost', '127.0.0.1'].includes(new URL(origin).hostname)

function press() {
  if (isConnected.value) void disconnectService(service.id)
  else void connectService(service.id)
}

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
      <Btn
        size="sm"
        :disabled="isSigningIn || servicesState.busy.has(service.id)"
        data-test="service-button"
        @click="press"
      >
        {{ button }}
      </Btn>
    </div>
    <p
      v-if="!isConnected && !isLocal"
      class="text-xs wrap-anywhere text-muted"
      data-test="service-address"
    >
      {{ texts.serviceAddressRefused(service.name, origin) }}
    </p>
    <p v-if="isSigningIn" class="text-[13px]" role="status" data-test="service-signing-in">
      {{ texts.signingInToService }}
    </p>
    <div v-if="service.state !== 'off'" class="flex flex-col gap-0.5 text-[13px] wrap-anywhere">
      <p v-if="isConnected && !isSigningIn" data-test="service-state">{{ texts.serviceConnected }}</p>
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
