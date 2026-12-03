<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import { machineLabel } from '../i18n';
import type { AgentProfileView, Machine, Session } from '../types';
import Btn from './Btn.vue';
import FolderPicker from './FolderPicker.vue';
import Modal from './Modal.vue';

const { profiles, machines, loading = false } = defineProps<{ profiles: AgentProfileView[]; machines: Machine[]; loading?: boolean }>();
const emit = defineEmits<{ close: []; created: [session: Session]; openSettings: [] }>();
const { t } = useI18n();

const selectedId = ref(profiles[0]?.id ?? '');
// The dialog can open before the list arrives
watch(
  () => profiles,
  (list) => {
    if (!list.some((p) => p.id === selectedId.value)) selectedId.value = list[0]?.id ?? '';
  },
);
const cwd = ref('');
const picking = ref(false);
const selected = computed(() => profiles.find((p) => p.id === selectedId.value));
const creating = ref(false);
const error = ref('');
const canCreate = computed(() => !!selected.value && cwd.value.trim() !== '' && !creating.value);

const groups = computed(() =>
  machines.map((m) => ({ machine: m, list: profiles.filter((p) => p.machineId === m.id) })).filter((g) => g.list.length > 0),
);

async function create() {
  if (!canCreate.value) return;
  creating.value = true;
  error.value = '';
  try {
    emit('created', await api.createSession(selected.value!.id, cwd.value.trim()));
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    creating.value = false;
  }
}
</script>

<template>
  <Modal :title="t('newSession.title')" @close="emit('close')">
    <p v-if="loading" class="text-[13px] text-muted">{{ t('newSession.loading') }}</p>

    <div v-else-if="profiles.length === 0" class="flex flex-col items-start gap-3">
      <p class="text-[13.5px] text-fg-2">{{ t('newSession.noProfiles') }}</p>
      <Btn variant="primary" @click="emit('openSettings')">{{ t('newSession.goToSettings') }}</Btn>
    </div>

    <form v-else id="new-session-form" class="flex flex-col gap-4" @submit.prevent="create">
      <div role="radiogroup" aria-labelledby="new-session-agent">
        <div class="mb-2 flex items-center justify-between gap-2">
          <h3 id="new-session-agent" class="text-[13px] font-semibold">{{ t('newSession.agent') }}</h3>
          <Btn size="sm" @click="emit('openSettings')">{{ t('newSession.manageAgents') }}</Btn>
        </div>
        <div v-for="g in groups" :key="g.machine.id" class="mb-2 last:mb-0">
          <p v-if="groups.length > 1" class="mb-1 text-xs font-medium text-muted">{{ machineLabel(g.machine) }}</p>
          <div class="flex flex-col gap-1.5">
            <label
              v-for="p in g.list"
              :key="p.id"
              class="flex cursor-pointer items-center gap-3 rounded-lg border px-3 py-2.5 transition-colors duration-100"
              :class="selectedId === p.id ? 'border-accent bg-accent-tint' : 'border-line hover:bg-surface-hover'"
            >
              <input v-model="selectedId" type="radio" name="profile" :value="p.id" class="accent-[var(--accent)]" />
              <span class="min-w-0 flex-1 truncate text-[14px] font-medium">{{ p.name }}</span>
              <span v-if="p.loggedIn === false" class="shrink-0 text-xs text-error">{{ t('agent.loggedOut') }}</span>
            </label>
          </div>
        </div>
      </div>

      <div>
        <label for="new-session-cwd" class="mb-2 block text-[13px] font-semibold">{{ t('newSession.cwd') }}</label>
        <div class="flex gap-2">
          <input
            id="new-session-cwd"
            v-model="cwd"
            class="h-9 min-w-0 flex-1 rounded-lg border border-line bg-bg px-3 font-mono text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none"
            :placeholder="t('newSession.cwdPlaceholder')"
            spellcheck="false"
          />
          <Btn :disabled="!selected" @click="picking = true">{{ t('common.browse') }}</Btn>
        </div>
      </div>

      <p v-if="error" class="rounded-lg border border-error-border bg-error-tint px-3 py-2 text-[13px] text-error" role="alert">{{ error }}</p>
    </form>

    <template v-if="!loading && profiles.length > 0" #footer>
      <Btn variant="quiet" @click="emit('close')">{{ t('common.cancel') }}</Btn>
      <Btn type="submit" form="new-session-form" variant="primary" :disabled="!canCreate">{{ creating ? t('newSession.starting') : t('newSession.create') }}</Btn>
    </template>

    <FolderPicker
      v-if="picking && selected"
      :machine-id="selected.machineId"
      :start="cwd"
      :title="t('newSession.pickCwd')"
      @close="picking = false"
      @pick="(path) => ((cwd = path), (picking = false))"
    />
  </Modal>
</template>
