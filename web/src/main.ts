import { createApp } from 'vue'
import App from './App.vue'
import { makeRouter } from './router'
import { texts } from './texts'
import './style.css'

document.title = texts.appName
createApp(App).use(makeRouter()).mount('#app')
