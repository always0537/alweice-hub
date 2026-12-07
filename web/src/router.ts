import { createRouter, createWebHistory, type RouterHistory } from 'vue-router'
import LoginView from './views/LoginView.vue'
import AgentsView from './views/AgentsView.vue'

export function makeRouter(history: RouterHistory = createWebHistory()) {
  return createRouter({
    history,
    routes: [
      { path: '/', redirect: '/agents' },
      { path: '/login', component: LoginView },
      { path: '/agents', component: AgentsView },
      { path: '/:rest(.*)*', redirect: '/agents' },
    ],
  })
}
