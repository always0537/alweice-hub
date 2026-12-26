// The device list (PRD-27) as This device and Devices of Settings read it, each for itself when it
// is shown.
import { onMounted, ref } from 'vue'
import { listDevices, type Device } from './api'
import { noteListAsked, refresh as refreshNotifications } from './notifications'
import { session } from './session'

/** The devices, read once mounted and at each `load`; `null` until read. */
export function useDeviceList() {
  const devices = ref<Device[] | null>(null)
  const loadFailed = ref(false)

  async function load() {
    loadFailed.value = false
    try {
      noteListAsked()
      devices.value = await listDevices()
    } catch {
      // Signed out (a 401) has already gone to /login; anything else is said by whoever shows it.
      if (session.signedIn) loadFailed.value = true
      return
    }
    // This device's switch goes by what the core says of this sign-in (an older core says nothing:
    // off).
    const mine = devices.value.find((d) => d.thisDevice)
    if (mine) void refreshNotifications(mine.notifications ?? false)
  }

  onMounted(load)
  return { devices, loadFailed, load }
}
