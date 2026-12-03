<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import { machineLabel } from '../i18n';
import { ago } from '../sessions';
import type { AgentProfileView, Choice, ExistingSession, Machine, NewSessionPreset, Session } from '../types';
import AgentLogo from './AgentLogo.vue';
import Btn from './Btn.vue';
import FolderPicker from './FolderPicker.vue';
import Icon from './Icon.vue';
import Modal from './Modal.vue';
import Select from './Select.vue';

const {
  profiles: allProfiles,
  machines,
  loading = false,
  preset,
} = defineProps<{ profiles: AgentProfileView[]; machines: Machine[]; loading?: boolean; preset?: NewSessionPreset }>();
const emit = defineEmits<{ close: []; created: [session: Session]; openSettings: [] }>();
const { t } = useI18n();

const profiles = computed(() => (preset ? allProfiles.filter((p) => p.machineId === preset.machineId) : allProfiles));
const presetMachine = computed(() => (preset ? machines.find((m) => m.id === preset.machineId) : undefined));

const selectedId = ref(profiles.value[0]?.id ?? '');
// The dialog can open before the list arrives
watch(
  profiles,
  (list) => {
    if (!list.some((p) => p.id === selectedId.value)) selectedId.value = list[0]?.id ?? '';
  },
);
const cwd = ref(preset?.cwd ?? '');
const picking = ref(false);
const selected = computed(() => profiles.value.find((p) => p.id === selectedId.value));
const creating = ref(false);
const error = ref('');
const canCreate = computed(() => !!selected.value && cwd.value.trim() !== '' && !creating.value);

const agentOptions = computed<Choice[]>(() =>
  profiles.value.map((p) => {
    const m = preset ? undefined : machines.find((x) => x.id === p.machineId);
    const notes = [m ? machineLabel(m) : '', p.loggedIn === false ? t('agent.loggedOut') : ''].filter(Boolean);
    return { id: p.id, label: p.name, description: notes.join(' · ') };
  }),
);

/** null while looking */
const existing = ref<ExistingSession[] | null>([]);
const existingError = ref('');
const pickedId = ref('');
let lookup = 0;
let lookupTimer: ReturnType<typeof setTimeout> | undefined;
watch(
  [selectedId, () => cwd.value.trim()],
  ([profileId, dir]) => {
    clearTimeout(lookupTimer);
    const ticket = ++lookup;
    pickedId.value = '';
    existingError.value = '';
    if (!profileId || !dir) {
      existing.value = [];
      return;
    }
    existing.value = null;
    lookupTimer = setTimeout(async () => {
      try {
        const list = await api.existingSessions(profileId, dir);
        if (ticket === lookup) existing.value = list;
      } catch (e) {
        if (ticket !== lookup) return;
        existing.value = [];
        existingError.value = (e as Error).message;
      }
    }, 300);
  },
  { immediate: true },
);
onBeforeUnmount(() => clearTimeout(lookupTimer));

const conversationOptions = computed<Choice[]>(() => {
  const now = Date.now();
  return [
    { id: '', label: t('newSession.newConversation') },
    ...(existing.value ?? []).map((x) => ({
      id: x.agentSessionId,
      label: x.title ?? t('session.untitled'),
      description: [x.updatedAt ? ago(x.updatedAt, now) : '', x.worktree ? t('newSession.inWorktree', { name: x.worktree }) : ''].filter(Boolean).join(' · ') || undefined,
    })),
  ];
});

const submitLabel = computed(() => {
  if (pickedId.value) return creating.value ? t('newSession.adding') : t('newSession.add');
  return creating.value ? t('newSession.starting') : t('newSession.create');
});

async function create() {
  if (!canCreate.value) return;
  creating.value = true;
  error.value = '';
  try {
    emit('created', await api.createSession(selected.value!.id, cwd.value.trim(), pickedId.value || undefined));
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    creating.value = false;
  }
}
</script>

<template>
  <Modal :title="presetMachine ? t('newSession.titleOn', { machine: machineLabel(presetMachine) }) : t('newSession.title')" @close="emit('close')">
    <p v-if="loading" class="text-[13px] text-muted">{{ t('newSession.loading') }}</p>

    <div v-else-if="profiles.length === 0" class="flex flex-col items-start gap-3">
      <p class="text-[13.5px] text-fg-2">
        {{ presetMachine ? t('newSession.noProfilesOnMachine', { machine: machineLabel(presetMachine) }) : t('newSession.noProfiles') }}
      </p>
      <Btn variant="primary" @click="emit('openSettings')">{{ t('newSession.goToSettings') }}</Btn>
    </div>

    <form v-else id="new-session-form" class="flex flex-col gap-4" @submit.prevent="create">
      <div>
        <div class="mb-1.5 flex items-center justify-between gap-2">
          <span id="new-session-agent" class="text-[13px] font-medium text-fg-2">{{ t('newSession.agent') }}</span>
          <Btn size="sm" variant="quiet" @click="emit('openSettings')">{{ t('newSession.manageAgents') }}</Btn>
        </div>
        <Select v-model="selectedId" :options="agentOptions" :label="t('newSession.agent')">
          <template #lead="{ option }">
            <AgentLogo :kind="profiles.find((p) => p.id === option.id)?.kind ?? ''" />
          </template>
        </Select>
        <p v-if="selected?.loggedIn === false" class="mt-1.5 text-xs text-error">{{ t('agent.loggedOut') }}</p>
      </div>

      <div v-if="preset?.cwd">
        <p class="mb-1.5 text-[13px] font-medium text-fg-2">{{ t('newSession.cwd') }}</p>
        <p class="flex h-9 items-center gap-2 rounded-lg border border-line bg-sunken px-3 text-[13px]">
          <Icon name="folder" :size="14" class="shrink-0 text-faint" />
          <span class="min-w-0 truncate font-mono text-fg" :data-tip="preset.cwd">{{ preset.cwd }}</span>
        </p>
      </div>
      <div v-else>
        <label for="new-session-cwd" class="mb-1.5 block text-[13px] font-medium text-fg-2">{{ t('newSession.cwd') }}</label>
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

      <div>
        <p class="mb-1.5 text-[13px] font-medium text-fg-2">{{ t('newSession.conversation') }}</p>
        <Select v-model="pickedId" :options="conversationOptions" :label="t('newSession.conversation')" :disabled="existing === null" />
        <p v-if="existing === null" class="mt-1.5 text-xs text-muted" role="status">{{ t('newSession.existingLoading') }}</p>
        <p v-else-if="existingError" class="mt-1.5 text-xs text-error">{{ existingError }}</p>
        <p v-else-if="cwd.trim() && existing.length === 0" class="mt-1.5 text-xs text-muted">{{ t('newSession.existingNone') }}</p>
      </div>

      <p v-if="error" class="rounded-lg border border-error-border bg-error-tint px-3 py-2 text-[13px] text-error" role="alert">{{ error }}</p>
    </form>

    <template v-if="!loading && profiles.length > 0" #footer>
      <Btn variant="quiet" @click="emit('close')">{{ t('common.cancel') }}</Btn>
      <Btn type="submit" form="new-session-form" variant="primary" :disabled="!canCreate">{{ submitLabel }}</Btn>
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
