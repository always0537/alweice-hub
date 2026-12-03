<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';
import type { PlanEntry } from '../types';
import Icon from './Icon.vue';

const { entries } = defineProps<{ entries: PlanEntry[] }>();
const { t } = useI18n();

const done = computed(() => entries.filter((e) => e.status === 'completed').length);
</script>

<template>
  <section class="rounded-xl border border-line bg-surface px-4 py-3 text-[14px]" :aria-label="t('plan.title')">
    <header class="mb-2 flex items-center gap-2">
      <Icon name="list" :size="15" class="text-faint" />
      <h3 class="flex-1 text-[13.5px] font-medium text-fg">{{ t('plan.title') }}</h3>
      <span class="font-mono text-xs text-muted tabular-nums" :aria-label="t('plan.progress', { done, total: entries.length })">
        {{ done }}/{{ entries.length }}
      </span>
    </header>
    <ol class="flex flex-col gap-1.5">
      <li v-for="(e, i) in entries" :key="i" class="flex items-start gap-2.5">
        <span class="mt-[3px] grid size-4 shrink-0 place-items-center" :aria-label="t(`plan.status.${e.status}`)">
          <Icon v-if="e.status === 'completed'" name="check" :size="14" class="text-muted" />
          <span v-else-if="e.status === 'in_progress'" class="size-2.5 rounded-full bg-working" />
          <span v-else class="size-2.5 rounded-full border-[1.5px] border-faint" />
        </span>
        <span
          class="min-w-0 leading-[1.55]"
          :class="{
            'text-muted line-through decoration-faint': e.status === 'completed',
            'font-medium text-fg': e.status === 'in_progress',
            'text-fg-2': e.status === 'pending',
          }"
        >
          {{ e.content }}
        </span>
      </li>
    </ol>
  </section>
</template>
