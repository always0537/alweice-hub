<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import type { AgentInfo, AgentProfileView, Choice, Machine } from '../types';
import AgentLogo from './AgentLogo.vue';
import Btn from './Btn.vue';
import FolderPicker from './FolderPicker.vue';
import Select from './Select.vue';

const { machine } = defineProps<{ machine: Machine }>();
/** Every machine's profiles; this page only touches its own */
const profiles = defineModel<AgentProfileView[]>('profiles', { required: true });
const { t } = useI18n();

const agents = ref<AgentInfo[] | null>(null);
const scanning = ref(false);
const error = ref('');
const busy = ref(false);
const picking = ref(false);

const form = ref({ kind: '', configDir: '', name: '' });
const renaming = ref<{ id: string; name: string } | null>(null);
const removing = ref<string | null>(null);

const mine = computed(() => profiles.value.filter((p) => p.machineId === machine.id));
const installed = computed(() => agents.value?.filter((a) => a.installed) ?? []);
const selected = computed(() => installed.value.find((a) => a.kind === form.value.kind));
const kindOptions = computed(() => installed.value.map((a) => ({ id: a.kind, label: a.label })));

async function scan() {
  scanning.value = true;
  error.value = '';
  try {
    agents.value = await api.agents(machine.id);
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    scanning.value = false;
  }
}
onMounted(scan);

watch(installed, (list) => {
  if (!list.some((a) => a.kind === form.value.kind)) form.value.kind = list[0]?.kind ?? '';
});

async function act(fn: () => Promise<void>) {
  busy.value = true;
  error.value = '';
  try {
    await fn();
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    busy.value = false;
  }
}

const add = () =>
  act(async () => {
    const p = await api.addProfile(machine.id, { ...form.value });
    profiles.value = [...profiles.value, p];
    form.value = { kind: form.value.kind, configDir: '', name: '' };
  });

const saveRename = () =>
  act(async () => {
    const r = renaming.value!;
    replace(await api.updateProfile(machine.id, r.id, { name: r.name }));
    renaming.value = null;
  });

const setDefaultModel = (id: string, model: string | null) =>
  act(async () => replace(await api.updateProfile(machine.id, id, { defaultModel: model || null })));

function replace(p: AgentProfileView) {
  profiles.value = profiles.value.map((x) => (x.id === p.id ? p : x));
}

const modelOptions = (p: AgentProfileView): Choice[] => [{ id: '', label: t('settings.agentDefaultModel') }, ...p.models];

const remove = (id: string) =>
  act(async () => {
    await api.removeProfile(machine.id, id);
    profiles.value = profiles.value.filter((x) => x.id !== id);
    removing.value = null;
  });

const loginTag = (v: boolean | null) =>
  v === true ? { text: t('agent.loggedIn'), cls: 'text-idle' } : v === false ? { text: t('agent.loggedOut'), cls: 'text-error' } : { text: '', cls: '' };

const input =
  'h-8 min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none disabled:opacity-55';
const label = 'mb-1 block text-xs font-medium text-muted';
</script>

<template>
  <div class="flex flex-col gap-6">
    <p v-if="error" class="rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13px] text-error" role="alert">
      {{ error }}
    </p>

    <section class="rounded-xl border border-line bg-sunken p-4">
      <div class="mb-3 flex items-center gap-2">
        <h3 class="flex-1 text-[13px] font-semibold">{{ t('settings.addAgent') }}</h3>
        <Btn size="sm" variant="quiet" :disabled="scanning" @click="scan">{{ scanning ? t('settings.scanning') : t('settings.rescan') }}</Btn>
      </div>

      <p v-if="!agents" class="text-[13px] text-muted">{{ scanning ? t('settings.scanningLong') : t('settings.scanFailed') }}</p>
      <p v-else-if="installed.length === 0" class="text-[13px] text-muted">
        {{ t('settings.noneInstalled', { agents: agents.map((a) => a.label).join(', ') }) }}
      </p>

      <form v-else class="grid grid-cols-[160px_minmax(0,1fr)] gap-x-3 gap-y-3 max-md:grid-cols-1" @submit.prevent="add">
        <div>
          <span :class="label">Agent</span>
          <Select v-model="form.kind" :options="kindOptions" label="Agent">
            <template #lead="{ option }"><AgentLogo :kind="option.id" /></template>
          </Select>
        </div>
        <div>
          <span :class="label">{{ t('settings.executable') }}</span>
          <p class="flex h-8 items-center truncate font-mono text-xs text-muted" :data-tip="selected?.path">
            {{ selected?.version ?? t('settings.unknownVersion') }} · {{ selected?.path }}
          </p>
        </div>

        <div class="col-span-full">
          <label :class="label" :for="`dir-${machine.id}`">{{ t('settings.configDir') }}</label>
          <div class="flex gap-2">
            <input
              :id="`dir-${machine.id}`"
              v-model="form.configDir"
              :class="[input, 'flex-1 font-mono']"
              :list="`dirs-${machine.id}`"
              :disabled="!selected?.supportsConfigDir"
              :placeholder="t('settings.configDirPlaceholder', { dir: selected?.defaultConfigDir ?? '' })"
              spellcheck="false"
            />
            <datalist :id="`dirs-${machine.id}`">
              <option v-for="d in selected?.configDirs" :key="d.dir" :value="d.dir">
                {{ loginTag(d.loggedIn).text }}
              </option>
            </datalist>
            <Btn size="sm" :disabled="!selected?.supportsConfigDir" @click="picking = true">{{ t('common.browse') }}</Btn>
          </div>
          <p v-if="selected && !selected.supportsConfigDir" class="mt-1 text-xs text-faint">{{ t('settings.defaultDirOnly', { agent: selected.label }) }}</p>
        </div>

        <div class="col-span-full flex items-end gap-2">
          <div class="flex-1">
            <label :class="label" :for="`name-${machine.id}`">{{ t('settings.name') }}</label>
            <input :id="`name-${machine.id}`" v-model="form.name" :class="[input, 'w-full']" maxlength="40" :placeholder="t('settings.namePlaceholder')" />
          </div>
          <Btn type="submit" variant="primary" :disabled="busy || !form.kind">{{ t('settings.add') }}</Btn>
        </div>
      </form>
    </section>

    <section>
      <h3 class="mb-2 text-[13px] font-semibold">{{ t('settings.registered') }}</h3>
      <p v-if="mine.length === 0" class="rounded-lg border border-dashed border-line-strong px-3.5 py-3 text-[13px] text-muted">
        {{ t('settings.noneRegistered') }}
      </p>
      <ul v-else class="divide-y divide-line rounded-lg border border-line">
        <li v-for="p in mine" :key="p.id" class="flex items-center gap-3 px-3.5 py-2.5 max-md:flex-wrap">
          <template v-if="renaming?.id === p.id">
            <label class="sr-only" :for="`rename-${p.id}`">{{ t('settings.newName') }}</label>
            <input :id="`rename-${p.id}`" v-model="renaming.name" :class="[input, 'flex-1']" maxlength="40" @keydown.enter="saveRename" />
            <Btn size="sm" variant="primary" :disabled="busy" @click="saveRename">{{ t('common.save') }}</Btn>
            <Btn size="sm" variant="quiet" @click="renaming = null">{{ t('common.cancel') }}</Btn>
          </template>
          <template v-else>
            <div class="min-w-0 flex-1">
              <p class="flex min-w-0 items-center gap-1.5 text-[14px] font-medium">
                <AgentLogo :kind="p.kind" />
                <span class="truncate">{{ p.name }}</span>
                <span v-if="loginTag(p.loggedIn).text" class="shrink-0 text-xs font-normal" :class="loginTag(p.loggedIn).cls">{{ loginTag(p.loggedIn).text }}</span>
              </p>
              <p class="truncate text-xs text-muted" :data-tip="p.resolvedConfigDir">
                {{ p.label }} · <span class="font-mono">{{ p.resolvedConfigDir }}</span>
              </p>
              <div class="mt-2 flex items-center gap-2">
                <span class="shrink-0 text-xs text-muted">{{ t('settings.defaultModel') }}</span>
                <div class="w-60 max-w-full">
                  <Select
                    size="sm"
                    :model-value="p.defaultModel ?? ''"
                    :options="modelOptions(p)"
                    :label="t('settings.defaultModel')"
                    :disabled="busy || p.models.length === 0"
                    @update:model-value="setDefaultModel(p.id, $event)"
                  />
                </div>
                <span v-if="p.models.length === 0" class="min-w-0 text-xs text-faint">{{ t('settings.noModelsYet') }}</span>
              </div>
            </div>
            <template v-if="removing === p.id">
              <span class="text-[13px] text-muted">{{ t('settings.removeHint') }}</span>
              <Btn size="sm" :disabled="busy" @click="remove(p.id)">{{ t('common.remove') }}</Btn>
              <Btn size="sm" variant="quiet" @click="removing = null">{{ t('common.cancel') }}</Btn>
            </template>
            <template v-else>
              <Btn size="sm" variant="quiet" @click="(renaming = { id: p.id, name: p.name }), (removing = null)">{{ t('settings.rename') }}</Btn>
              <Btn size="sm" variant="quiet" @click="(removing = p.id), (renaming = null)">{{ t('common.remove') }}</Btn>
            </template>
          </template>
        </li>
      </ul>
    </section>

    <FolderPicker
      v-if="picking"
      :machine-id="machine.id"
      :start="form.configDir"
      :title="t('settings.pickConfigDir')"
      @close="picking = false"
      @pick="(path) => ((form.configDir = path), (picking = false))"
    />
  </div>
</template>
