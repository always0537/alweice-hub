<script setup lang="ts">
// One session, read-only.
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import { sessionsState } from '../sessions'
import { texts } from '../texts'

const route = useRoute()
const id = computed(() => String(route.params.id))
const current = computed(() => sessionsState.sessions?.find((s) => s.id === id.value) ?? null)
</script>

<template>
  <section v-if="current" class="flex flex-col gap-4">
    <h1 class="text-2xl font-semibold" data-test="session-heading">
      {{ current.title || texts.untitled }}
    </h1>
  </section>
  <p v-else data-test="session-loading">{{ texts.loading }}</p>
</template>
