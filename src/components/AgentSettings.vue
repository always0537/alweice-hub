<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { machineLabel } from '../i18n';
import type { AgentProfileView, Machine } from '../types';
import Btn from './Btn.vue';
import MachineAgents from './MachineAgents.vue';
import Modal from './Modal.vue';

const { machines } = defineProps<{ machines: Machine[] }>();
const profiles = defineModel<AgentProfileView[]>('profiles', { required: true });
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();

const activeId = ref(machines[0]?.id ?? '');
const counts = computed(() => {
  const c: Record<string, number> = {};
  for (const p of profiles.value) c[p.machineId] = (c[p.machineId] ?? 0) + 1;
  return c;
});

// WAI-ARIA tabs: arrow keys switch
function onTabKey(e: KeyboardEvent) {
  const i = machines.findIndex((m) => m.id === activeId.value);
  const next = e.key === 'ArrowRight' ? i + 1 : e.key === 'ArrowLeft' ? i - 1 : null;
  if (next === null) return;
  activeId.value = machines[(next + machines.length) % machines.length].id;
}
</script>

<template>
  <Modal :title="t('settings.title')" wide @close="emit('close')">
    <div class="-mx-5 -mt-4 mb-4 flex gap-1 overflow-x-auto overflow-y-hidden border-b border-line px-5" role="tablist" :aria-label="t('settings.machines')" @keydown="onTabKey">
      <button
        v-for="m in machines"
        :id="`tab-${m.id}`"
        :key="m.id"
        type="button"
        role="tab"
        class="-mb-px flex items-center gap-2 border-b-2 px-3 py-2.5 text-[13px] whitespace-nowrap transition-colors duration-100"
        :class="m.id === activeId ? 'border-accent font-semibold text-fg' : 'border-transparent text-muted hover:text-fg'"
        :aria-selected="m.id === activeId"
        :aria-controls="`panel-${m.id}`"
        :tabindex="m.id === activeId ? 0 : -1"
        @click="activeId = m.id"
      >
        {{ machineLabel(m) }}
        <span class="font-mono text-[11px] font-normal text-faint">{{ m.address }}</span>
        <span class="rounded-full bg-sunken px-1.5 font-mono text-[11px] font-normal text-muted">
          {{ counts[m.id] ?? 0 }}
        </span>
      </button>
    </div>

    <template v-for="m in machines" :key="m.id">
      <!-- v-show keeps each tab's scan and half-filled form -->
      <div v-show="m.id === activeId" :id="`panel-${m.id}`" role="tabpanel" :aria-labelledby="`tab-${m.id}`">
        <MachineAgents v-model:profiles="profiles" :machine="m" />
      </div>
    </template>

    <template #footer>
      <Btn variant="primary" @click="emit('close')">{{ t('common.done') }}</Btn>
    </template>
  </Modal>
</template>
