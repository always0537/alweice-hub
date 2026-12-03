<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import type { Machine, RemoteStatus } from '../types';
import Btn from './Btn.vue';

const { machine } = defineProps<{ machine: Machine }>();
const emit = defineEmits<{ removed: [] }>();
const { t } = useI18n();

const status = ref<RemoteStatus | null>(null);
const action = ref<'check' | 'install' | 'start' | 'remove' | null>(null);
const error = ref('');
const confirmRemove = ref(false);

async function run(kind: NonNullable<typeof action.value>, fn: () => Promise<void>) {
  action.value = kind;
  error.value = '';
  try {
    await fn();
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    action.value = null;
  }
}

const check = () =>
  run('check', async () => {
    status.value = null;
    status.value = await api.remoteStatus(machine.id);
  });
const install = () => run('install', async () => void (status.value = await api.installRemote(machine.id)));
const start = () => run('start', async () => void (status.value = await api.startRemote(machine.id)));
const remove = () => run('remove', async () => (await api.removeMachine(machine.id), emit('removed')));
onMounted(check);

const manual = computed(() => machine.ssh?.os === 'windows');

const target = computed(() => (machine.ssh?.port ? `${machine.ssh.target} -p ${machine.ssh.port}` : machine.ssh?.target));

const state = computed(() => {
  const s = status.value;
  if (!s) return null;
  if (!s.target) return { text: t('machines.unsupported', { platform: `${s.os} ${s.arch}` }), tone: 'text-error' };
  if (!s.installed) return { text: t('machines.notInstalled'), tone: 'text-muted', install: 'install' as const };
  if (!s.version) return { text: t('machines.cannotRun'), tone: 'text-error', install: 'reinstall' as const };
  if (s.version !== s.currentVersion)
    return { text: t('machines.outdated', { version: s.version, current: s.currentVersion }), tone: 'text-fg', install: 'update' as const, start: !s.running };
  if (!s.running) return { text: t('machines.stopped', { version: s.version }), tone: 'text-muted', start: true };
  return { text: t('machines.running', { version: s.version }), tone: 'text-idle' };
});

const facts = computed(() => {
  const s = status.value;
  if (!s) return [];
  const list = [`${s.os} ${s.arch}`];
  if (s.installed && s.autostart !== null) list.push(s.autostart ? t('machines.autostartOn') : t('machines.autostartOff'));
  return list;
});
</script>

<template>
  <div class="flex flex-col gap-4">
    <p v-if="error" class="rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13px] whitespace-pre-line text-error" role="alert">
      {{ error }}
    </p>

    <section class="rounded-xl border border-line bg-sunken p-4">
      <div class="mb-3 flex items-center gap-2">
        <h3 class="min-w-0 flex-1 truncate text-[13px] font-semibold">
          {{ t('machines.hubOn') }} <span class="font-mono font-normal text-muted">ssh {{ target }}</span>
        </h3>
        <Btn size="sm" variant="quiet" :disabled="!!action" @click="check">{{ action === 'check' ? t('machines.checking') : t('machines.check') }}</Btn>
      </div>

      <p v-if="!status" class="text-[13px] text-muted">{{ action === 'check' ? t('machines.checkingLong') : t('machines.checkFailed') }}</p>
      <template v-else-if="state">
        <p class="text-[14px] font-medium" :class="state.tone">{{ state.text }}</p>
        <p class="mt-1 text-xs text-muted">{{ facts.join(' · ') }}</p>
        <p v-if="status.linger === false" class="mt-2 text-xs text-muted">{{ t('machines.noLinger') }}</p>
        <p v-if="state.install && manual && status.release" class="mt-3 text-[13px] text-muted">
          {{ t('machines.manualWindows', { version: status.currentVersion, file: status.release.file }) }}
          <a :href="status.release.page" target="_blank" rel="noopener noreferrer" class="text-accent underline underline-offset-2">{{ t('machines.downloadPage') }}</a>
        </p>
        <div v-if="(state.install && !manual) || state.start" class="mt-3 flex items-center gap-2">
          <Btn v-if="state.install && !manual" variant="primary" :disabled="!!action" @click="install">
            {{ action === 'install' ? t('machines.installing') : t(`machines.${state.install}`, { version: status.currentVersion }) }}
          </Btn>
          <Btn v-if="state.start" :disabled="!!action" @click="start">{{ action === 'start' ? t('machines.starting') : t('machines.start') }}</Btn>
          <span v-if="action === 'install'" class="text-xs text-muted">{{ t('machines.installingHint') }}</span>
        </div>
      </template>
    </section>

    <p class="text-[13px] text-muted">{{ t('machines.notConnectedYet') }}</p>

    <section class="flex items-center gap-2 border-t border-line pt-4">
      <template v-if="confirmRemove">
        <span class="flex-1 text-[13px] text-muted">{{ t('machines.removeHint') }}</span>
        <Btn size="sm" :disabled="!!action" @click="remove">{{ t('common.remove') }}</Btn>
        <Btn size="sm" variant="quiet" @click="confirmRemove = false">{{ t('common.cancel') }}</Btn>
      </template>
      <Btn v-else size="sm" variant="quiet" @click="confirmRemove = true">{{ t('machines.remove') }}</Btn>
    </section>
  </div>
</template>
