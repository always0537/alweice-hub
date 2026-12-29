<script setup lang="ts">
// Services of Settings (PRD-72): the outside services this Hub is signed in to for its agents, with
// the tools each has. Shown as the services say: none is left out and no name is known here.
import { onMounted } from 'vue'
import { refreshServices, servicesState } from '../../services'
import { texts } from '../../texts'
import ServiceCard from './ServiceCard.vue'

onMounted(refreshServices)
</script>

<template>
  <div class="flex flex-col gap-3" data-test="services">
    <div class="flex flex-col gap-1 text-[13px] text-muted" data-test="services-notes">
      <p>{{ texts.servicesWhen }}</p>
      <p>{{ texts.servicesScope }}</p>
    </div>
    <p
      v-if="servicesState.loadProblem !== null"
      class="text-[13px] wrap-anywhere text-error"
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
    <ServiceCard v-for="s in servicesState.list ?? []" :key="s.id" :service="s" />
  </div>
</template>
