import { defineComponent, onMounted } from 'vue'
import { createRouter, createWebHistory, useRouter, type RouterHistory } from 'vue-router'
import { session } from './session'
import { openAgentSettings } from './ui'
import LoginView from './views/LoginView.vue'

// Only who is asked for is read off these addresses (workspace/tabs.ts): what shows is drawn from
// the tabs, whatever the address is by then (`PartContent`).
const Nothing = { render: () => null }

/**
 * The old agent page's address: once signed in, it opens Agent settings over `/`. It stays a
 * route of its own; the catch-all would send it to `/` before anything could open the dialog.
 * Signed out, it does nothing: App.vue sends the address to /login.
 */
const AgentsAddress = defineComponent({
  setup() {
    const router = useRouter()
    onMounted(() => {
      if (!session.signedIn) return
      openAgentSettings()
      void router.replace('/')
    })
    return () => null
  },
})

export function makeRouter(history: RouterHistory = createWebHistory()) {
  return createRouter({
    history,
    routes: [
      { path: '/', component: Nothing },
      { path: '/login', component: LoginView },
      { path: '/agents', component: AgentsAddress },
      { path: '/sessions/:id', component: Nothing },
      // A conversation of another machine (PRD-33).
      { path: '/m/:machine/sessions/:id', component: Nothing },
      // A file of this machine or another (PRD-37): the code stands for its path.
      { path: '/files/:code', component: Nothing },
      { path: '/m/:machine/files/:code', component: Nothing },
      { path: '/:rest(.*)*', redirect: '/' },
    ],
  })
}
