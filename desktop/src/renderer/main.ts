import { createApp } from 'vue';
import App from './App.vue';
import { TITLES } from './texts.ts';

document.title = TITLES.loading;
createApp(App).mount('#app');
