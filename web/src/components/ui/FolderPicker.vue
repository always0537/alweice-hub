<script setup lang="ts">
// Picks a folder on the machine the core runs on: a browser can't read local paths, so the core
// lists the subfolders (GET /api/dirs) and you walk through them. Opens at `start`, or at the
// home folder when `start` is empty or can't be opened.
import { onMounted, ref } from 'vue'
import { ApiError, listDirs, type DirListing, type MachineId } from '../../api'
import { texts } from '../../texts'
import Btn from './Btn.vue'
import Icon from './Icon.vue'
import Modal from './Modal.vue'

// `machine`: whose folders (PRD-33); this one's unless given.
const { start = '', machine = 'local' } = defineProps<{ start?: string; machine?: MachineId }>()
const emit = defineEmits<{ close: []; pick: [path: string] }>()

const listing = ref<DirListing | null>(null)
const pathInput = ref('')
const error = ref('')
const loading = ref(false)

async function open(path = '') {
  loading.value = true
  error.value = ''
  try {
    listing.value = await listDirs(path, machine)
    pathInput.value = listing.value.path
  } catch (e) {
    error.value = e instanceof ApiError ? e.message : String(e)
  } finally {
    loading.value = false
  }
}

function enter(name: string) {
  const base = listing.value!.path
  const sep = base.includes('\\') ? '\\' : '/'
  open(base.endsWith(sep) ? base + name : base + sep + name)
}

onMounted(async () => {
  await open(start)
  if (error.value && start) await open()
})

const row =
  'flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[13px] text-fg hover:bg-sunken focus-visible:bg-sunken'
</script>

<template>
  <Modal :title="texts.chooseFolder" @close="emit('close')">
    <!-- Not a <form>: the picker opens inside other dialogs' forms, and forms cannot nest. -->
    <div class="mb-3 flex items-center gap-2">
      <button
        type="button"
        class="inline-grid size-8 shrink-0 place-items-center rounded-lg border border-line text-muted enabled:hover:bg-sunken enabled:hover:text-fg disabled:opacity-40"
        :disabled="!listing?.parent || loading"
        :aria-label="texts.folderUp"
        :data-tip="texts.folderUp"
        data-test="folder-up"
        @click="open(listing!.parent!)"
      >
        <Icon name="arrowUp" :size="14" />
      </button>
      <label class="sr-only" for="folder-path">{{ texts.folderCurrent }}</label>
      <input
        id="folder-path"
        v-model="pathInput"
        class="h-8 min-w-0 flex-1 rounded-lg border border-line bg-bg px-2.5 font-mono text-[12.5px] text-fg focus:border-accent focus:outline-none"
        spellcheck="false"
        @keydown.enter.prevent="open(pathInput)"
      />
      <Btn size="sm" variant="quiet" :disabled="loading" @click="open(pathInput)">
        {{ texts.folderGo }}
      </Btn>
    </div>

    <div
      v-if="listing && listing.roots.length > 1"
      class="mb-3 flex flex-wrap gap-1.5"
      role="group"
      :aria-label="texts.folderDrives"
    >
      <button
        v-for="r in listing.roots"
        :key="r"
        type="button"
        class="rounded-md border border-line px-2 py-0.5 font-mono text-xs text-muted hover:text-fg"
        @click="open(r)"
      >
        {{ r }}
      </button>
    </div>

    <p
      v-if="error"
      class="mb-3 rounded-lg border border-line px-3 py-2 text-[13px] text-error"
      role="alert"
      data-test="folder-error"
    >
      {{ error }}
    </p>

    <div
      class="scroll-thin h-[min(320px,45dvh)] overflow-y-auto rounded-lg border border-line p-1"
      :aria-busy="loading"
    >
      <p v-if="listing && listing.dirs.length === 0" class="px-2.5 py-3 text-[13px] text-faint">
        {{ texts.folderEmpty }}
      </p>
      <ul v-else-if="listing">
        <li v-for="d in listing.dirs" :key="d">
          <button
            type="button"
            :class="row"
            :data-tip="texts.folderOpen(d)"
            data-test="folder-entry"
            @click="enter(d)"
          >
            <Icon name="folder" :size="15" class="text-faint" />
            <span class="min-w-0 flex-1 truncate" :class="d.startsWith('.') ? 'text-muted' : ''">
              {{ d }}
            </span>
            <Icon name="chevron" :size="13" class="text-faint" />
          </button>
        </li>
      </ul>
    </div>

    <template #footer>
      <span class="mr-auto min-w-0 truncate font-mono text-xs text-muted" :data-tip="listing?.path">
        {{ listing?.path }}
      </span>
      <Btn variant="quiet" @click="emit('close')">{{ texts.cancel }}</Btn>
      <Btn
        variant="primary"
        :disabled="!listing || loading"
        data-test="folder-pick"
        @click="emit('pick', listing!.path)"
      >
        {{ texts.folderPick }}
      </Btn>
    </template>
  </Modal>
</template>
