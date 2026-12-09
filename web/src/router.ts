import { createRouter, createWebHistory, type RouterHistory } from 'vue-router'
import LoginView from './views/LoginView.vue'
import AgentsView from './views/AgentsView.vue'
import SessionView from './views/SessionView.vue'

export function makeRouter(history: RouterHistory = createWebHistory()) {
  return createRouter({
    history,
    routes: [
      { path: '/', redirect: '/agents' },
      { path: '/login', component: LoginView },
      { path: '/agents', component: AgentsView },
      { path: '/sessions/:id', component: SessionView },
      { path: '/:rest(.*)*', redirect: '/agents' },
    ],
  })
}
