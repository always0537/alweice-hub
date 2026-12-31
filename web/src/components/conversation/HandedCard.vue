<script setup lang="ts">
import { computed, provide } from 'vue'
import type { Handed } from './handed'
import HandedHead from './HandedHead.vue'
import { machineKey } from './machine'
import RequestCard from './RequestCard.vue'

const props = defineProps<{ handed: Handed; searched?: boolean }>()

provide(
  machineKey,
  computed(() => props.handed.request?.machine ?? 'local'),
)
</script>

<template>
  <div :data-handed="handed.key" data-test="handed">
    <RequestCard
      v-if="handed.request && handed.result === null"
      :key="handed.key"
      :session-id="handed.request.session"
      :request="handed.request.asked"
      :view-only="!handed.canAnswer"
    >
      <HandedHead :handed="handed" :searched="searched" />
    </RequestCard>
    <section
      v-else
      class="flex flex-col gap-2 rounded-lg border border-line bg-surface px-3 py-2 text-[13.5px]"
      data-test="handed-over"
    >
      <HandedHead :handed="handed" :searched="searched" />
      <div v-if="handed.result !== null" class="flex items-center gap-3">
        <span
          v-if="handed.request"
          class="min-w-0 flex-1 break-words text-fg-2"
          data-test="handed-title"
          >{{ handed.request.asked.title }}</span
        >
        <span class="font-medium break-words text-fg" data-test="handed-result">{{
          handed.result
        }}</span>
      </div>
    </section>
  </div>
</template>
