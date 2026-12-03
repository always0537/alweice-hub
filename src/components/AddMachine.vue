<script setup lang="ts">
import { ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import type { Machine, MachineOs } from '../types';
import Btn from './Btn.vue';

const emit = defineEmits<{ added: [machine: Machine] }>();
const { t } = useI18n();

const OSES: { os: MachineOs; label: string }[] = [
  { os: 'linux', label: 'machines.osLinux' },
  { os: 'darwin', label: 'machines.osDarwin' },
  { os: 'windows', label: 'machines.osWindows' },
];
const blank = () => ({ target: '', port: '', name: '', os: null as MachineOs | null });
const form = ref(blank());
const busy = ref(false);
const error = ref('');

async function add() {
  busy.value = true;
  error.value = '';
  try {
    emit('added', await api.addMachine(form.value));
    form.value = blank();
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    busy.value = false;
  }
}

const input =
  'h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none';
const label = 'mb-1 block text-xs font-medium text-muted';
const segment = 'h-7 rounded-[5px] px-3 text-[13px] font-medium transition-colors duration-100';
</script>

<template>
  <div class="flex flex-col gap-4">
    <p v-if="error" class="rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13px] whitespace-pre-line text-error" role="alert">
      {{ error }}
    </p>
    <section class="rounded-xl border border-line bg-sunken p-4">
      <h3 class="mb-1 text-[13px] font-semibold">{{ t('machines.addTitle') }}</h3>
      <p class="mb-3 text-[13px] text-muted">{{ t('machines.addHint') }}</p>
      <form class="grid grid-cols-[minmax(0,1fr)_100px] gap-x-3 gap-y-3 max-md:grid-cols-1" @submit.prevent="add">
        <div>
          <label :class="label" for="machine-target">{{ t('machines.target') }}</label>
          <input id="machine-target" v-model="form.target" :class="[input, 'font-mono']" :placeholder="t('machines.targetPlaceholder')" spellcheck="false" autocomplete="off" required />
        </div>
        <div>
          <label :class="label" for="machine-port">{{ t('machines.port') }}</label>
          <input id="machine-port" v-model="form.port" :class="[input, 'font-mono']" inputmode="numeric" :placeholder="t('machines.portPlaceholder')" />
        </div>
        <div class="col-span-full">
          <span :class="label" id="machine-os">{{ t('machines.os') }}</span>
          <div class="inline-flex rounded-md border border-line bg-bg p-0.5" role="group" aria-labelledby="machine-os">
            <button
              v-for="o in OSES"
              :key="o.os"
              type="button"
              :class="[segment, form.os === o.os ? 'bg-surface text-fg shadow-sm' : 'text-muted hover:text-fg']"
              :aria-pressed="form.os === o.os"
              @click="form.os = o.os"
            >
              {{ t(o.label) }}
            </button>
          </div>
        </div>
        <div class="col-span-full flex items-end gap-2">
          <div class="flex-1">
            <label :class="label" for="machine-name">{{ t('settings.name') }}</label>
            <input id="machine-name" v-model="form.name" :class="input" maxlength="40" :placeholder="t('machines.namePlaceholder')" />
          </div>
          <Btn type="submit" variant="primary" :disabled="busy || !form.target.trim() || !form.os">{{ busy ? t('machines.adding') : t('settings.add') }}</Btn>
        </div>
      </form>
    </section>
    <p class="text-[13px] text-muted">{{ t('machines.requirements') }}</p>
  </div>
</template>
