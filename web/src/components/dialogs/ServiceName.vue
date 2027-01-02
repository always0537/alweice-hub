<script setup lang="ts">
import { type Account, type Service, servicesState } from '../../services'
import { texts } from '../../texts'
import InfoTip from '../ui/InfoTip.vue'
import ServiceLogo from '../ui/ServiceLogo.vue'

const { service, account } = defineProps<{ service: Service; account: Account }>()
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
    <div v-if="account.state !== 'off'" class="text-xs break-words text-muted">
      <p
        v-if="account.state === 'connected' && servicesState.signingIn?.account !== account.id"
        data-test="service-state"
      >
        {{ texts.serviceConnected }}
      </p>
      <p v-if="account.signedInAs !== null" data-test="service-account">
        {{ texts.signedInAs(account.signedInAs) }}
      </p>
      <p v-if="account.sites.length > 0" data-test="service-sites">
        {{ texts.serviceSites(account.sites) }}
      </p>
    </div>
  </div>
</template>
