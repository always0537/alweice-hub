<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { machineLabel } from '../i18n';
import type { AgentProfileView, Machine } from '../types';
import AddMachine from './AddMachine.vue';
import Btn from './Btn.vue';
import Icon from './Icon.vue';
import MachineAgents from './MachineAgents.vue';
import Modal from './Modal.vue';
import RemoteMachine from './RemoteMachine.vue';

const machines = defineModel<Machine[]>('machines', { required: true });
const profiles = defineModel<AgentProfileView[]>('profiles', { required: true });
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();

const ADD = 'add-machine';
const activeId = ref(machines.value[0]?.id ?? ADD);
const tabIds = computed(() => [...machines.value.map((m) => m.id), ADD]);
const counts = computed(() => {
  const c: Record<string, number> = {};
  for (const p of profiles.value) c[p.machineId] = (c[p.machineId] ?? 0) + 1;
  return c;
});

// WAI-ARIA tabs: arrow keys switch
function onTabKey(e: KeyboardEvent) {
  const ids = tabIds.value;
  const i = ids.indexOf(activeId.value);
  const next = e.key === 'ArrowRight' ? i + 1 : e.key === 'ArrowLeft' ? i - 1 : null;
  if (next === null) return;
  activeId.value = ids[(next + ids.length) % ids.length];
}

function added(m: Machine) {
  machines.value = [...machines.value, m];
  activeId.value = m.id;
}

function removed(id: string) {
  machines.value = machines.value.filter((m) => m.id !== id);
  activeId.value = machines.value[0]?.id ?? ADD;
}

const tab = '-mb-px flex items-center gap-2 border-b-2 px-3 py-2.5 text-[13px] whitespace-nowrap transition-colors duration-100';
const tabState = (id: string) => (id === activeId.value ? 'border-accent font-semibold text-fg' : 'border-transparent text-muted hover:text-fg');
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
        :class="[tab, tabState(m.id)]"
        :aria-selected="m.id === activeId"
        :aria-controls="`panel-${m.id}`"
        :tabindex="m.id === activeId ? 0 : -1"
        @click="activeId = m.id"
      >
        {{ machineLabel(m) }}
        <span class="font-mono text-[11px] font-normal text-faint">{{ m.address }}</span>
        <span v-if="!m.ssh" class="rounded-full bg-sunken px-1.5 font-mono text-[11px] font-normal text-muted">
          {{ counts[m.id] ?? 0 }}
        </span>
      </button>
      <button
        :id="`tab-${ADD}`"
        type="button"
        role="tab"
        :class="[tab, tabState(ADD)]"
        :aria-selected="activeId === ADD"
        :aria-controls="`panel-${ADD}`"
        :tabindex="activeId === ADD ? 0 : -1"
        @click="activeId = ADD"
      >
        <Icon name="plus" :size="13" />
        {{ t('machines.addTab') }}
      </button>
    </div>

    <template v-for="m in machines" :key="m.id">
      <!-- v-show keeps each tab's scan and half-filled form -->
      <div v-show="m.id === activeId" :id="`panel-${m.id}`" role="tabpanel" :aria-labelledby="`tab-${m.id}`">
        <RemoteMachine v-if="m.ssh" :machine="m" @removed="removed(m.id)" />
        <MachineAgents v-else v-model:profiles="profiles" :machine="m" />
      </div>
    </template>
    <div v-show="activeId === ADD" :id="`panel-${ADD}`" role="tabpanel" :aria-labelledby="`tab-${ADD}`">
      <AddMachine @added="added" />
    </div>

    <template #footer>
      <Btn variant="primary" @click="emit('close')">{{ t('common.done') }}</Btn>
    </template>
  </Modal>
</template>
