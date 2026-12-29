<script setup lang="ts">
// A marketplace: when it was last checked for newer plugins, whether the Hub does that by itself,
// Refresh, which downloads it again, and Remove, which asks first, in the row.
import { computed, ref, useTemplateRef } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import { useNow } from '../../now'
import { failureText } from '../../pluginFailures'
import {
  isUnfinished,
  jobText,
  type PluginsContext,
  useAutoUpdate,
  usePluginRequest,
  waitingButton,
} from '../../pluginView'
import {
  type Marketplace,
  refreshMarketplace,
  removeMarketplace,
  setMarketplaceAutoUpdate,
} from '../../plugins'
import { texts } from '../../texts'
import { ago } from '../../time'
import Btn from '../ui/Btn.vue'
import AutoUpdate from './AutoUpdate.vue'
import PluginFailure from './PluginFailure.vue'

const { marketplace, context } = defineProps<{
  marketplace: Marketplace
  context: PluginsContext
}>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const now = useNow(30_000)
const check = computed(() =>
  context.followed.state.checks.find((check) => check.marketplace === marketplace.id),
)
const checked = computed(() =>
  check.value?.checking
    ? texts.checkingForUpdates
    : texts.checkedForUpdates(ago(Date.parse(marketplace.refreshedAt) / 1000, now.value)),
)

const job = computed(() =>
  context.followed.state.jobs
    .filter((job) => job.kind === 'refresh' && job.marketplace === marketplace.id)
    .at(-1),
)
const { busy: refreshBusy, refused: refreshRefused, run: runRefresh } = usePluginRequest(
  () => context,
)
const refreshing = computed(() => {
  if (job.value && isUnfinished(job.value)) return jobText(job.value)
  return refreshBusy.value ? texts.pluginJob.waiting : null
})
/** A refused request is later than the job that failed. */
const refreshFailure = computed(
  () =>
    refreshRefused.value ??
    (job.value?.error ? failureText(job.value.error, context.machineName) : null),
)

function refresh() {
  if (refreshing.value !== null) return
  removeRefused.value = null
  void runRefresh('refresh', () => refreshMarketplace(context.machine, marketplace.id))
}

const {
  on: isAuto,
  busy: autoBusy,
  refused: autoRefused,
  turn: turnAuto,
} = useAutoUpdate(
  () => context,
  () => marketplace.autoUpdate,
  (on) => setMarketplaceAutoUpdate(context.machine, marketplace.id, on),
)

const asking = ref(false)
const { busy: removeBusy, refused: removeRefused, run: runRemove } = usePluginRequest(() => context)

function ask() {
  removeRefused.value = null
  asking.value = true
}

async function remove() {
  await runRemove(null, () => removeMarketplace(context.machine, marketplace.id))
  asking.value = false
}
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-2 py-2.5 outline-none first:pt-0"
    :aria-label="marketplace.name"
    data-test="marketplace"
    :data-id="marketplace.id"
  >
    <div class="flex flex-wrap items-center gap-x-3 gap-y-1.5">
      <div class="min-w-32 flex-1">
        <p class="text-[14px] font-medium break-words" data-test="marketplace-name">
          {{ marketplace.name }}
        </p>
        <p class="text-xs break-all text-muted" data-test="marketplace-address">
          {{ marketplace.url }}
        </p>
        <p class="text-xs text-muted" data-test="marketplace-checked">
          {{ checked }}
        </p>
        <AutoUpdate
          v-if="isAuto !== null"
          :on="isAuto"
          :busy="autoBusy"
          data-test="marketplace-auto-update"
          @change="turnAuto"
        />
      </div>
      <div v-if="!asking" class="flex flex-wrap gap-1.5">
        <Btn
          size="sm"
          :class="waitingButton"
          :aria-disabled="refreshing !== null || undefined"
          data-test="marketplace-refresh"
          @click="refresh"
        >
          {{ refreshing ?? texts.refresh }}
        </Btn>
        <Btn size="sm" variant="quiet" data-test="marketplace-remove" @click="ask">
          {{ texts.remove }}
        </Btn>
      </div>
    </div>
    <PluginFailure
      v-if="autoRefused"
      :text="autoRefused.text"
      :detail="autoRefused.detail"
      data-test="auto-update-failure"
    />
    <p
      v-if="marketplace.error"
      class="text-xs break-words whitespace-pre-line text-error"
      data-test="marketplace-error"
    >
      {{ marketplace.error }}
    </p>
    <p
      v-if="check?.error"
      class="text-xs break-words whitespace-pre-line text-error"
      data-test="marketplace-check-error"
    >
      {{ texts.couldntCheckForUpdates(check.error) }}
    </p>
    <PluginFailure
      v-if="refreshFailure"
      :text="refreshFailure.text"
      :detail="refreshFailure.detail"
      :busy="refreshing !== null"
      :retry="refresh"
    />
    <PluginFailure v-if="removeRefused" :text="removeRefused.text" :detail="removeRefused.detail" />
    <div
      v-if="asking"
      class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
    >
      <p class="text-[13px] break-words" data-test="marketplace-remove-text">
        {{ texts.removeMarketplaceConfirm(marketplace.name, context.machineName) }}
      </p>
      <div class="flex justify-end gap-2">
        <Btn
          size="sm"
          variant="quiet"
          data-test="marketplace-cancel-remove"
          @click="asking = false"
        >
          {{ texts.cancel }}
        </Btn>
        <Btn
          size="sm"
          :class="waitingButton"
          :aria-disabled="removeBusy || undefined"
          data-test="marketplace-confirm-remove"
          @click="remove"
        >
          {{ texts.remove }}
        </Btn>
      </div>
    </div>
  </li>
</template>
