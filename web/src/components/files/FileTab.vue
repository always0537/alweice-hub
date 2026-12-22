<script setup lang="ts">
// A file's tab (PRD-37 C6): reads the file's first piece to know what it is, then hands a text to
// the editor (EditTab, PRD-40) and anything else to the viewer of its kind (files/viewers.ts). The
// tab itself shows every state without content (loading, empty, cannot be read, the machine
// offline or too old), and the notices above a content shown that may be out of date: the file
// gone, the machine offline. Those notices sit outside the viewer, so the viewer is never mounted
// again for them and keeps where it was scrolled to.
//
// Once a file has an `EditDoc` it is that one's to read, and the tab does not wait for a first
// piece: words not saved show although the machine is offline or the file is gone. What the tab
// goes by then is its watch alone, as `entry` is a new one after unlocking, or when the file came
// back from its draft, and nothing was read into it. Notices about unsaved words take the place of
// the tab's own. Only when the file turns out to be no text (`not-text`) is it the tab's again.
//
// The file is watched (files/watch.ts): a change of its time or size makes `version` go up and
// the viewer reloads; the file gone and back, or a machine back online, reads the first piece
// again. A forward that timed out (`MACHINE_UNREACHABLE` while the machine is still connected)
// is not taken as the machine offline and is not tried again by itself: only Retry, or the
// machine really going offline and coming back, reads again.
import { computed, onBeforeUnmount, watch } from 'vue'
import { ApiError, type MachineId } from '../../api'
import { filesSupport, readChunk } from '../../files/api'
import { editOf } from '../../files/edit/edits'
import { reachOf } from '../../files/edit/reach'
import { fileTabEntry, isKept, keepFirst } from '../../files/fileTabs'
import { viewerFor, viewerKindOf } from '../../files/viewers'
import { watchStat, type WatchChange } from '../../files/watch'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import EditTab from './EditTab.vue'

const props = defineProps<{ machine: MachineId; path: string; line?: number }>()

const entry = fileTabEntry(props.machine, props.path)
let mounted = true

const name = computed(() =>
  props.machine === 'local' ? texts.localMachine : (machineOf(props.machine)?.name ?? props.machine),
)
const remoteVersion = computed(
  () => machineOf(props.machine)?.remoteVersion ?? texts.versionUnknown,
)

const doc = computed(() => editOf(props.machine, props.path))
/** The tab itself read what the file is. */
const isRead = () => entry.status === 'ready' || entry.status === 'empty'
/** What it is, as last read; an empty one goes by its name. */
const kind = computed(() => {
  if (entry.status === 'empty') return viewerKindOf(props.path, 'text')
  return entry.status === 'ready' ? entry.kind : null
})
const isText = () => kind.value !== null && ['text', 'markdown', 'html'].includes(kind.value)
/** The editor shows it. */
const editing = computed(() => (doc.value ? doc.value.phase !== 'not-text' : isText()))

const support = computed(() => filesSupport(props.machine))
const offline = computed(() => {
  if (!editing.value) return isRead() && (support.value !== 'ok' || entry.watchOffline)
  // Right after unlocking the machines are not read yet; of a Hub too old the editor says so.
  if (reachOf(props.machine) === 'unknown' || support.value === 'outdated') return false
  return support.value !== 'ok' || entry.watchOffline
})
/** What the editor tells about unsaved words says it all. */
const told = computed(() => editing.value && !!doc.value?.notice)
const stale = computed(() => offline.value && !told.value)
const gone = computed(() => (editing.value || isRead()) && entry.gone && !told.value)
const staleText = computed(() =>
  editing.value && doc.value?.phase === 'loading'
    ? texts.filesOffline(name.value)
    : texts.filesOfflineStale(name.value),
)

/** Offline, or connected to a Hub whose API is not this one's. */
function unavailable(): 'offline' | 'incompatible' {
  const m = machineOf(props.machine)
  return m?.state === 'connected' && m.compatible === false ? 'incompatible' : 'offline'
}

async function readFirst() {
  const seq = ++entry.reading
  const had = isRead()
  if (!had) entry.status = 'loading'
  const current = () => mounted && isKept(entry) && entry.reading === seq
  try {
    const chunk = await readChunk(props.machine, props.path, 0)
    if (!current()) return
    entry.gone = false
    entry.watchOffline = false
    entry.message = null
    entry.size = chunk.size
    entry.mtime = chunk.mtime
    entry.statted = true
    if (chunk.kind === 'empty') {
      entry.status = 'empty'
      entry.kind = null
      entry.text = null
      entry.scroll = null
      entry.rendered = null
      keepFirst(entry, null)
      return
    }
    const kind = viewerKindOf(props.path, chunk.kind === 'binary' ? 'binary' : 'text')
    if (entry.status === 'ready' && entry.kind === kind) {
      entry.version++
    } else {
      // Read for the first time, a place there already came with the tab from another window.
      if (entry.kind !== null) {
        entry.scroll = null
        entry.rendered = null
      }
      entry.kind = kind
      entry.text = null
      // Only the text viewer starts from this piece; the others read the file themselves.
      keepFirst(entry, kind === 'text' ? chunk : null)
    }
    entry.status = 'ready'
  } catch (e) {
    if (!current()) return
    failed(e, had)
  }
}

function failed(e: unknown, had: boolean) {
  const code = e instanceof ApiError ? e.code : null
  const message = e instanceof Error ? e.message : null
  if (code === 'FILE_NOT_FOUND') {
    if (had) {
      entry.gone = true
    } else {
      entry.status = 'missing'
      entry.message = message
    }
  } else if (code === 'NOT_A_FILE') {
    entry.status = 'not-file'
    entry.message = message
  } else if (code === 'FILE_UNREADABLE' || code === 'DIR_NOT_ABSOLUTE') {
    entry.status = 'unreadable'
    entry.message = message
  } else if (code === 'MACHINE_OFFLINE') {
    if (had) entry.watchOffline = true
    else entry.status = 'offline'
  } else if (code === 'MACHINE_INCOMPATIBLE') {
    if (!had) entry.status = 'incompatible'
  } else if (code === 'NOT_FOUND') {
    entry.status = 'outdated'
  } else if (had && (code === null || code === 'MACHINE_UNREACHABLE')) {
    // A forward that timed out or a connection cut while reading: what is shown stays, and the
    // next change the watch hears reads again.
  } else {
    entry.status = 'failed'
  }
}

/** Reads the file unless the machine cannot be asked; says why when it cannot. */
function load() {
  const s = filesSupport(props.machine)
  if (s === 'outdated') entry.status = 'outdated'
  else if (s === 'offline') entry.status = unavailable()
  else void readFirst()
}

function onChange(c: WatchChange) {
  if (c.type === 'offline') {
    // Not known yet is told the same way.
    if (reachOf(props.machine) !== 'unknown') entry.watchOffline = true
    return
  }
  if (c.type === 'online') {
    entry.watchOffline = false
    if (editing.value) return
    if (entry.status === 'offline' || entry.status === 'failed') void readFirst()
    return
  }
  // The watch only passes on a stat while the machine answers.
  entry.watchOffline = false
  const item = c.item
  if (item.kind === 'missing' || (item.kind === 'dir' && editing.value)) {
    entry.gone = true
    return
  }
  if (item.kind === 'dir') {
    if (!['failed', 'loading', 'not-file'].includes(entry.status)) void readFirst()
    return
  }
  const size = item.size ?? 0
  const mtime = item.mtime ?? 0
  const changed = entry.statted && (mtime !== entry.mtime || size !== entry.size)
  if (editing.value || !entry.statted) {
    entry.mtime = mtime
    entry.size = size
    entry.statted = true
  }
  if (editing.value) {
    entry.gone = false
    if (!changed) return
    entry.version++
    // Not taken yet, with the editor there: a viewer mounted later must not start from it.
    keepFirst(entry, null)
    return
  }
  if (
    (isRead() && entry.gone) ||
    entry.status === 'missing' ||
    entry.status === 'not-file' ||
    entry.status === 'unreadable'
  ) {
    entry.gone = false
    void readFirst()
  } else if ((entry.status === 'empty' && size > 0) || (entry.status === 'ready' && size === 0)) {
    // What it is may have changed with it.
    void readFirst()
  } else if (entry.status === 'ready' && changed) {
    entry.mtime = mtime
    entry.size = size
    entry.version++
  }
}

/** Reads what the file is now that it is no text: what was read before says it is one. */
function readAsOther() {
  entry.status = 'loading'
  load()
}

const isOther = () => doc.value?.phase === 'not-text'
if (isOther() && isText()) readAsOther()
else if (!editing.value && !isRead()) load()
watch(isOther, (other) => {
  if (other) readAsOther()
  else if (doc.value) void readFirst()
})
// The user settled what was told of the file: made again or not, only the disk says. The watch
// would take a while to; a new one is told at once.
watch(told, (now) => {
  if (now || !entry.gone) return
  entry.gone = false
  stopWatching()
  stopWatching = watchStat(props.machine, [props.path], onChange)
})
// What the last watch heard of the machine: a new one tells `offline` again when it still is,
// and never `online` for a machine back while this tab was not shown.
entry.watchOffline = false
let stopWatching = watchStat(props.machine, [props.path], onChange)

watch(support, (s, before) => {
  // Nothing is watched on a Hub without file routes: once updated, it is.
  if (before === 'outdated' && s !== 'outdated') {
    stopWatching()
    stopWatching = watchStat(props.machine, [props.path], onChange)
  }
  if (editing.value) return
  if (!['offline', 'incompatible', 'outdated'].includes(entry.status)) return
  if (s === 'ok') void readFirst()
  else entry.status = s === 'outdated' ? 'outdated' : unavailable()
})

onBeforeUnmount(() => {
  mounted = false
  stopWatching()
})

function retry() {
  void readFirst()
}
</script>

<template>
  <section class="flex min-h-0 flex-1 flex-col" data-test="file-tab">
    <p
      v-if="stale"
      role="status"
      class="shrink-0 border-b border-line bg-sunken px-4 py-1.5 text-center text-[13px] text-muted"
      data-test="file-offline"
    >
      {{ staleText }}
    </p>
    <p
      v-if="gone"
      role="status"
      class="shrink-0 border-b border-line bg-sunken px-4 py-1.5 text-center text-[13px] text-muted"
      data-test="file-gone"
    >
      {{ texts.fileGone }}
    </p>
    <div
      v-if="editing || (entry.status === 'ready' && entry.kind !== null)"
      class="flex min-h-0 flex-1 flex-col"
      :class="stale || gone ? 'opacity-60' : ''"
      :data-stale="stale || undefined"
      :data-gone="gone || undefined"
    >
      <EditTab v-if="editing" :machine="machine" :path="path" :line="line" />
      <component
        :is="viewerFor(entry.kind)"
        v-else-if="entry.kind !== null"
        :key="entry.kind"
        :machine="machine"
        :path="path"
        :line="line"
        :version="entry.version"
      />
    </div>
    <div v-else class="min-h-0 flex-1 overflow-y-auto p-6 text-[13.5px] text-muted">
      <p v-if="entry.status === 'loading'" data-test="file-loading">{{ texts.loading }}</p>
      <p
        v-else-if="entry.status === 'empty'"
        :class="stale || gone ? 'opacity-60' : ''"
        :data-stale="stale || undefined"
        :data-gone="gone || undefined"
        data-test="file-empty"
      >
        {{ texts.fileEmpty }}
      </p>
      <p
        v-else-if="
          entry.status === 'missing' || entry.status === 'not-file' || entry.status === 'unreadable'
        "
        data-test="file-error"
      >
        {{ entry.message }}
      </p>
      <template v-else-if="entry.status === 'failed'">
        <p data-test="file-error">{{ texts.fileUnreadable }}</p>
        <Btn class="mt-4" data-test="file-retry" @click="retry">{{ texts.retry }}</Btn>
      </template>
      <p v-else-if="entry.status === 'offline'" data-test="file-offline">
        {{ texts.filesOffline(name) }}
      </p>
      <p v-else-if="entry.status === 'outdated'" data-test="file-outdated">
        {{ texts.filesOutdated(name, remoteVersion) }}
      </p>
      <p v-else-if="entry.status === 'incompatible'" data-test="file-incompatible">
        {{ texts.machineIncompatibleComposer }}
      </p>
    </div>
  </section>
</template>
