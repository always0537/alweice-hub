<script setup lang="ts">
import { useRouter } from 'vue-router'
import { logout } from '../api'
import { session } from '../session'
import { texts } from '../texts'

const router = useRouter()

async function signOut() {
  try {
    await logout()
    session.signedIn = false
    session.signedOutNotice = false
    await router.replace('/login')
  } catch {
    // A 401 has already sent the app to /login, and "Can't reach" is already on screen.
  }
}
</script>

<template>
  <section>
    <div class="flex items-center justify-between">
      <h1 class="text-2xl font-semibold">{{ texts.agentsTitle }}</h1>
      <button
        type="button"
        class="rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100"
        @click="signOut"
      >
        {{ texts.signOut }}
      </button>
    </div>
  </section>
</template>
