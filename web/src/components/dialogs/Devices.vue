<script setup lang="ts">
// The device list (PRD-27): every browser signed in to the Hub, this one first, with whether it
// is in use or locked, when it was last used and whether fingerprint unlock is on. A name is
// renamed by clicking it (Enter or leaving the field saves, Escape cancels); a device is removed
// (signed out) after a question. Removing this one signs out here too. This device's row sets up
// fingerprint unlock, always with the password first (PRD-27 decision 6), or says why it can't be
// used at this address; whether the device has a fingerprint reader or a PIN is the browser's
// business (decision 25), so nothing asks it beforehand. Messages from the core are shown as it
// wrote them. Each row also says whether that device has notifications on (PRD-25); this one
// turns them on or off here (NotificationSwitch), or says why it can't.
import { computed, nextTick, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { ApiError, listDevices, removeDevice, renameDevice, type Device } from '../../api'
import { lockState } from '../../lock'
import {
  noteListAsked,
  notificationState,
  refresh as refreshNotifications,
} from '../../notifications'
import { useNow } from '../../now'
import { setUpPasskey } from '../../passkeySetup'
import { session } from '../../session'
import { texts } from '../../texts'
import { ago } from '../../time'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'
import NotificationSwitch from './NotificationSwitch.vue'

const emit = defineEmits<{ close: [] }>()
const router = useRouter()
const now = useNow(30_000)

const devices = ref<Device[] | null>(null)
const loadFailed = ref(false)
/** What the last rename or removal came to, when it did not go as asked. */
const notice = ref('')

async function load() {
  loadFailed.value = false
  try {
    noteListAsked()
    devices.value = await listDevices()
  } catch {
    // Signed out (a 401) has already gone to /login; anything else is said here.
    if (session.signedIn) loadFailed.value = true
    return
  }
  // This device's switch goes by what the core says of this sign-in (an older core says nothing:
  // off).
  const mine = devices.value.find((d) => d.thisDevice)
  if (mine) void refreshNotifications(mine.notifications ?? false)
}

onMounted(load)

/** Whether a device has notifications on; this one's as its switch stands, mid-switch too. */
function notificationsOn(d: Device): boolean {
  if (!d.thisDevice) return d.notifications ?? false
  if (notificationState.busy !== null) return notificationState.busy === 'off'
  return notificationState.status === 'on'
}

const lastUsed = (d: Device) =>
  d.lastUsedAt === null ? texts.lastUsedNever : texts.lastUsed(ago(d.lastUsedAt, now.value))

/** Why fingerprint unlock can't be set up at this address; `null` when it can. */
const passkeyWhyNot = computed(() => {
  switch (lockState.device?.passkeyAvailable) {
    case 'needs_https':
      return texts.passkeyNeedsHttps
    case 'use_localhost':
      return texts.passkeyUseLocalhost(location.port)
    case 'needs_hostname':
      return texts.passkeyNeedsHostname
    default:
      return null
  }
})

// Setting up fingerprint unlock for this device: the password first, always.
const settingUp = ref(false)
const setupPassword = ref('')
const setupError = ref('')
const setupBusy = ref(false)
const setupInput = ref<HTMLInputElement[]>([])

async function startSetup() {
  renamingId.value = null
  removingId.value = null
  settingUp.value = true
  setupPassword.value = ''
  setupError.value = ''
  await nextTick()
  setupInput.value[0]?.focus()
}

async function submitSetup() {
  if (setupBusy.value) return
  setupBusy.value = true
  setupError.value = ''
  try {
    const outcome = await setUpPasskey(setupPassword.value)
    if (outcome.kind === 'done') {
      settingUp.value = false
      setupPassword.value = ''
      await load()
    } else if (outcome.kind === 'failed') {
      setupError.value = outcome.message
      if (outcome.code === 'WRONG_PASSWORD') setupPassword.value = ''
    }
  } finally {
    setupBusy.value = false
  }
}

// Renaming, one row at a time.
const renamingId = ref<string | null>(null)
const renameText = ref('')
const renameError = ref('')
const renameBusy = ref(false)
/** The text of the last attempt: leaving the field does not send it again. */
let tried = ''
const renameInput = ref<HTMLInputElement[]>([])

async function startRename(d: Device) {
  // A save under way (leaving the field sent it) decides first whether its row stays in edit.
  if (renameBusy.value) return
  removingId.value = null
  settingUp.value = false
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
    // Left without a change since the last try: nothing to send.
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
  // The row may leave edit meanwhile (Remove or Set up fingerprint pressed): the answer then
  // touches only the list and the notice, never another row's edit.
  const stillEditing = () => renamingId.value === d.id
  try {
    const renamed = await renameDevice(d.id, renameText.value)
    if (stillEditing()) renamingId.value = null
    const list = devices.value ?? []
    devices.value = list.map((x) => (x.id === renamed.id ? renamed : x))
    // The lock screen shows this device's name: the new one from now on, not after its next read.
    if (renamed.thisDevice && lockState.device) lockState.device.name = renamed.name
  } catch (e) {
    if (!session.signedIn) return
    if (e instanceof ApiError && e.status === 400) {
      // The core's words: a name must be 1 to 60 characters.
      if (stillEditing()) renameError.value = e.message
      else notice.value = e.message
      return
    }
    // Signed out meanwhile (404 DEVICE_GONE), or anything else: the list as it is now.
    if (stillEditing()) renamingId.value = null
    notice.value = texts.renameDeviceFailed
    await load()
  } finally {
    renameBusy.value = false
  }
}

// Removing, after a question in the row.
const removingId = ref<string | null>(null)
const removeBusy = ref(false)

function askRemove(d: Device) {
  renamingId.value = null
  settingUp.value = false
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
    // The core already ended this sign-in and cleared its cookie: as Sign out, without the
    // "Signed out" notice. `logout()` is not sent: with no sign-in left it would answer 401,
    // which would put that notice up.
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
  <Modal :title="texts.devices" @close="emit('close')">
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
          <template v-if="d.thisDevice && !d.passkey">
            <p v-if="passkeyWhyNot" class="text-xs text-fg-2" data-test="device-passkey-why">
              {{ passkeyWhyNot }}
            </p>
            <form
              v-else-if="settingUp"
              class="flex flex-col gap-1.5 rounded-lg border border-line bg-sunken px-3 py-2.5"
              data-test="device-passkey-form"
              @submit.prevent="submitSetup"
            >
              <p class="text-[13px] font-medium" data-test="device-passkey-title">
                {{ texts.passkeyPasswordTitle }}
              </p>
              <label for="device-passkey-password" class="text-xs font-medium text-muted">
                {{ texts.passwordLabel }}
              </label>
              <!-- Not saved by the browser, as on the sign-in page. -->
              <input
                id="device-passkey-password"
                ref="setupInput"
                v-model="setupPassword"
                type="password"
                autocomplete="off"
                :class="input"
                data-test="device-passkey-password"
                @keydown.esc.stop.prevent="settingUp = false"
              />
              <p
                v-if="setupError"
                class="text-xs text-error"
                role="alert"
                data-test="device-passkey-error"
              >
                {{ setupError }}
              </p>
              <div class="flex justify-end gap-2">
                <Btn size="sm" variant="quiet" @click="settingUp = false">{{ texts.cancel }}</Btn>
                <Btn
                  type="submit"
                  size="sm"
                  variant="primary"
                  :disabled="setupBusy"
                  data-test="device-passkey-submit"
                >
                  {{ texts.passkeySetUp }}
                </Btn>
              </div>
            </form>
            <Btn
              v-else
              size="sm"
              class="self-start"
              data-test="device-set-up"
              @click="startSetup"
            >
              {{ texts.setUpFingerprint }}
            </Btn>
          </template>
          <NotificationSwitch v-if="d.thisDevice" @switched="load" />
        </li>
      </ul>
    </div>
  </Modal>
</template>
