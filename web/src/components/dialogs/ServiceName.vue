<script setup lang="ts">
import { type Service, servicesState } from '../../services'
import { texts } from '../../texts'
import InfoTip from '../ui/InfoTip.vue'
import ServiceLogo from '../ui/ServiceLogo.vue'

const { service } = defineProps<{ service: Service }>()
defineSlots<{ default?(): unknown }>()
</script>

<template>
  <div class="min-w-0">
    <div class="flex items-center gap-1">
      <ServiceLogo class="mr-1" :service="service.id" />
      <h4 class="min-w-0 text-[14px] font-semibold break-words">{{ service.name }}</h4>
      <InfoTip :label="texts.aboutPlugin(service.name)">
        <div class="flex flex-col gap-1.5 break-words">
          <p class="text-fg" data-test="service-about">{{ service.about }}</p>
          <slot />
        </div>
      </InfoTip>
    </div>
    <div v-if="service.state !== 'off'" class="text-xs break-words text-muted">
      <p
        v-if="service.state === 'connected' && servicesState.signingIn?.service !== service.id"
        data-test="service-state"
      >
        {{ texts.serviceConnected }}
      </p>
      <p v-if="service.account !== null" data-test="service-account">
        {{ texts.signedInAs(service.account) }}
      </p>
      <p v-if="service.sites.length > 0" data-test="service-sites">
        {{ texts.serviceSites(service.sites) }}
      </p>
    </div>
  </div>
</template>
