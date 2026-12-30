<script setup lang="ts">
import { nextTick, ref } from 'vue'
import { useRouter } from 'vue-router'
import { ApiError, removeDevice, renameDevice, type Device } from '../../api'
import { useDeviceList } from '../../deviceList'
import { lockState } from '../../lock'
import { notificationState } from '../../notifications'
import { useNow } from '../../now'
import { session } from '../../session'
import { texts } from '../../texts'
import { ago } from '../../time'
import Btn from '../ui/Btn.vue'

const emit = defineEmits<{ close: [] }>()
const router = useRouter()
const now = useNow(30_000)

const { devices, loadFailed, load } = useDeviceList()
const notice = ref('')

function notificationsOn(d: Device): boolean {
  if (!d.thisDevice) return d.notifications ?? false
  if (notificationState.busy !== null) return notificationState.busy === 'off'
  return notificationState.status === 'on'
}

const lastUsed = (d: Device) =>
  d.lastUsedAt === null ? texts.lastUsedNever : texts.lastUsed(ago(d.lastUsedAt, now.value))

const renamingId = ref<string | null>(null)
const renameText = ref('')
const renameError = ref('')
const renameBusy = ref(false)
let tried = ''
const renameInput = ref<HTMLInputElement[]>([])

async function startRename(d: Device) {
  if (renameBusy.value) return
  removingId.value = null
  renamingId.value = d.id
  renameText.value = d.name
  renameError.value = ''
  tried = d.name
  await nextTick()
  renameInput.value[0]?.select()
}

function cancelRename() {
  renamingId.value = null
}

async function saveRename(d: Device, { onLeave = false } = {}) {
  if (renamingId.value !== d.id || renameBusy.value) return
  if (onLeave && renameText.value === tried) {
    if (!renameError.value) renamingId.value = null
    return
  }
  if (renameText.value === d.name) {
    renamingId.value = null
    return
  }
  tried = renameText.value
  renameBusy.value = true
  notice.value = ''
  const stillEditing = () => renamingId.value === d.id
  try {
    const renamed = await renameDevice(d.id, renameText.value)
    if (stillEditing()) renamingId.value = null
    const list = devices.value ?? []
    devices.value = list.map((x) => (x.id === renamed.id ? renamed : x))
    if (renamed.thisDevice && lockState.device) lockState.device.name = renamed.name
  } catch (e) {
    if (!session.signedIn) return
    if (e instanceof ApiError && e.status === 400) {
      if (stillEditing()) renameError.value = e.message
      else notice.value = e.message
      return
    }
    if (stillEditing()) renamingId.value = null
    notice.value = texts.renameDeviceFailed
    await load()
  } finally {
    renameBusy.value = false
  }
}

const removingId = ref<string | null>(null)
const removeBusy = ref(false)

function askRemove(d: Device) {
  renamingId.value = null
  notice.value = ''
  removingId.value = d.id
}

async function confirmRemove(d: Device) {
  if (removeBusy.value) return
  removeBusy.value = true
  notice.value = ''
  try {
    await removeDevice(d.id)
  } catch (e) {
    removeBusy.value = false
    if (!session.signedIn) return
    removingId.value = null
    notice.value =
      e instanceof ApiError && e.code === 'DEVICE_GONE'
        ? texts.deviceAlreadySignedOut(d.name)
        : texts.removeDeviceFailed(d.name)
    if (e instanceof ApiError && e.code === 'DEVICE_GONE') await load()
    return
  }
  removeBusy.value = false
  removingId.value = null
  if (d.thisDevice) {
    emit('close')
    session.signedIn = false
    session.signedOutNotice = null
    await router.replace('/login')
    return
  }
  await load()
}

const input =
  'h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg focus:border-accent focus:outline-none'
</script>

<template>
  <div class="flex flex-col gap-3">
    <p v-if="notice" class="text-[13px] text-error" role="alert" data-test="devices-notice">
      {{ notice }}
    </p>
    <div v-if="loadFailed" class="flex flex-col items-start gap-2" data-test="devices-failed">
      <p class="text-[13px] text-error">{{ texts.devicesLoadFailed }}</p>
      <Btn size="sm" data-test="devices-retry" @click="load">{{ texts.retry }}</Btn>
    </div>
    <p v-else-if="devices === null" class="text-[13px] text-muted" data-test="devices-loading">
      {{ texts.loadingDevices }}
    </p>
    <ul v-else class="divide-y divide-line rounded-lg border border-line">
      <li
        v-for="d in devices"
        :key="d.id"
        class="flex flex-col gap-2 px-3.5 py-2.5"
        data-test="device"
      >
        <form
          v-if="renamingId === d.id"
          class="flex flex-col gap-1"
          @submit.prevent="saveRename(d)"
        >
          <input
            ref="renameInput"
            v-model="renameText"
            :aria-label="texts.fieldName"
            :class="input"
            data-test="device-rename-input"
            @keydown.esc.stop.prevent="cancelRename"
            @blur="saveRename(d, { onLeave: true })"
          />
          <p
            v-if="renameError"
            class="text-xs text-error"
            role="alert"
            data-test="device-rename-error"
          >
            {{ renameError }}
          </p>
        </form>
        <div v-else class="flex items-start gap-3">
          <div class="min-w-0 flex-1">
            <p class="flex min-w-0 items-center gap-1.5 text-[14px] font-medium">
              <button
                type="button"
                class="min-w-0 truncate rounded text-left hover:underline"
                :data-tip="texts.rename"
                data-test="device-name"
                @click="startRename(d)"
              >
                {{ d.name }}
              </button>
              <span
                v-if="d.thisDevice"
                class="shrink-0 rounded-full border border-accent px-1.5 text-[11px] leading-4 font-normal text-accent"
                data-test="device-this"
                >{{ texts.thisDevice }}</span
              >
            </p>
            <p class="flex flex-wrap items-center gap-x-1 text-xs text-muted">
              <span data-test="device-state">{{ texts.deviceState[d.state] }}</span>
              <span aria-hidden="true">·</span>
              <span data-test="device-last-used">{{ lastUsed(d) }}</span>
              <span aria-hidden="true">·</span>
              <span data-test="device-passkey">{{
                d.passkey ? texts.fingerprintOn : texts.fingerprintOff
              }}</span>
              <span aria-hidden="true">·</span>
              <span data-test="device-notifications">{{
                notificationsOn(d) ? texts.notificationsOn : texts.notificationsOff
              }}</span>
            </p>
          </div>
          <Btn
            v-if="removingId !== d.id"
            size="sm"
            variant="quiet"
            class="shrink-0"
            data-test="device-remove"
            @click="askRemove(d)"
          >
            {{ texts.remove }}
          </Btn>
        </div>
        <div
          v-if="removingId === d.id"
          class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
        >
          <p class="text-[13px]" data-test="device-remove-text">
            {{ texts.removeDeviceConfirm(d.name) }}
          </p>
          <div class="flex justify-end gap-2">
            <Btn size="sm" variant="quiet" data-test="device-cancel-remove" @click="removingId = null">
              {{ texts.cancel }}
            </Btn>
            <Btn
              size="sm"
              :disabled="removeBusy"
              data-test="device-confirm-remove"
              @click="confirmRemove(d)"
            >
              {{ texts.remove }}
            </Btn>
          </div>
        </div>
      </li>
    </ul>
  </div>
</template>
