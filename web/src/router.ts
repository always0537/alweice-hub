import { defineComponent, onMounted } from 'vue'
import { createRouter, createWebHistory, useRouter, type RouterHistory } from 'vue-router'
import { session } from './session'
import { openAgentSettings } from './ui'
import LoginView from './views/LoginView.vue'
import ConversationView from './components/conversation/ConversationView.vue'
import FileTabPage from './components/workspace/FileTabPage.vue'

// `/` draws nothing itself: App.vue shows the empty state there (and for an address whose
// conversation is not on the list). A file's address (PRD-37) draws the current file tab
// (`FileTabPage`); while its code is read, once it no longer works and once its machine is
// removed, App.vue shows Loading…, "This link no longer works." and the empty state instead.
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
      { path: '/sessions/:id', component: ConversationView },
      // A conversation of another machine (PRD-33).
      { path: '/m/:machine/sessions/:id', component: ConversationView },
      // A file of this machine or another (PRD-37): the code stands for its path.
      { path: '/files/:code', component: FileTabPage },
      { path: '/m/:machine/files/:code', component: FileTabPage },
      { path: '/:rest(.*)*', redirect: '/' },
    ],
  })
}
