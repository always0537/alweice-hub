<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import type { DirListing } from '../types';
import Btn from './Btn.vue';
import Icon from './Icon.vue';
import Modal from './Modal.vue';

// Browsers can't give real local paths, so the server lists folders
const { machineId, start = '', title } = defineProps<{ machineId: string; start?: string; title: string }>();
const emit = defineEmits<{ close: []; pick: [path: string] }>();
const { t } = useI18n();

const listing = ref<DirListing | null>(null);
const pathInput = ref('');
const error = ref('');
const loading = ref(false);

async function open(path?: string) {
  loading.value = true;
  error.value = '';
  try {
    listing.value = await api.dirs(machineId, path);
    pathInput.value = listing.value.path;
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    loading.value = false;
  }
}

function enter(name: string) {
  const base = listing.value!.path;
  const sep = base.includes('\\') ? '\\' : '/';
  open(base.endsWith(sep) ? base + name : base + sep + name);
}

// Fall back to the home folder when start doesn't exist
onMounted(async () => {
  await open(start || undefined);
  if (error.value && start) await open();
});

const row =
  'flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[13px] text-fg hover:bg-sunken focus-visible:bg-sunken';
</script>

<template>
  <Modal :title="title" @close="emit('close')">
    <form class="mb-3 flex items-center gap-2" @submit.prevent="open(pathInput)">
      <button
        type="button"
        class="inline-grid size-8 shrink-0 place-items-center rounded-lg border border-line text-muted enabled:hover:bg-surface-hover enabled:hover:text-fg disabled:opacity-40"
        :disabled="!listing?.parent || loading"
        :aria-label="t('folder.up')"
        :data-tip="t('folder.up')"
        @click="open(listing!.parent!)"
      >
        <Icon name="chevron" :size="14" class="-rotate-90" />
      </button>
      <label class="sr-only" for="folder-path">{{ t('folder.current') }}</label>
      <input
        id="folder-path"
        v-model="pathInput"
        class="h-8 min-w-0 flex-1 rounded-lg border border-line bg-bg px-2.5 font-mono text-[12.5px] text-fg focus:border-accent focus:outline-none"
        spellcheck="false"
      />
      <Btn type="submit" size="sm" variant="quiet" :disabled="loading">{{ t('folder.go') }}</Btn>
    </form>

    <div v-if="listing && listing.roots.length > 1" class="mb-3 flex flex-wrap gap-1.5" role="group" :aria-label="t('folder.drives')">
      <button
        v-for="r in listing.roots"
        :key="r"
        type="button"
        class="rounded-md border border-line px-2 py-0.5 font-mono text-xs text-muted hover:border-line-strong hover:text-fg"
        @click="open(r)"
      >
        {{ r }}
      </button>
    </div>

    <p v-if="error" class="mb-3 rounded-lg border border-error-border bg-error-tint px-3 py-2 text-[13px] text-error" role="alert">{{ error }}</p>

    <div class="scroll-thin h-[min(320px,45dvh)] overflow-y-auto rounded-lg border border-line p-1" :aria-busy="loading">
      <p v-if="listing && listing.dirs.length === 0" class="px-2.5 py-3 text-[13px] text-faint">{{ t('folder.empty') }}</p>
      <ul v-else-if="listing">
        <li v-for="d in listing.dirs" :key="d">
          <button type="button" :class="row" :data-tip="t('folder.open', { name: d })" @click="enter(d)">
            <Icon name="folder" :size="15" class="text-faint" />
            <span class="min-w-0 flex-1 truncate" :class="d.startsWith('.') ? 'text-fg-2' : ''">{{ d }}</span>
            <Icon name="chevron" :size="13" class="text-faint" />
          </button>
        </li>
      </ul>
    </div>

    <template #footer>
      <span class="mr-auto min-w-0 truncate font-mono text-xs text-muted" :data-tip="listing?.path">{{ listing?.path }}</span>
      <Btn variant="quiet" @click="emit('close')">{{ t('common.cancel') }}</Btn>
      <Btn variant="primary" :disabled="!listing || loading" @click="emit('pick', listing!.path)">{{ t('folder.pick') }}</Btn>
    </template>
  </Modal>
</template>
