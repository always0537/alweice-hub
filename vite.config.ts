import { defineConfig, type Plugin } from 'vite';
import vue from '@vitejs/plugin-vue';
import tailwindcss from '@tailwindcss/vite';
import { handleApi } from './server/api.ts';
import { shutdownSessions } from './server/sessions.ts';

const api: Plugin = {
  name: 'alweice-api',
  configureServer(server) {
    // Vite restarts when server/ changes; close agent processes owned by the old modules
    server.httpServer?.once('close', () => void shutdownSessions());
    server.middlewares.use((req, res, next) => {
      handleApi(req, res).then((handled) => handled || next(), next);
    });
  },
};

// The dev server listens on all interfaces; server/api.ts keeps non-loopback requests read-only
// unless HUB_ALLOW_LAN=1. npm start binds to 127.0.0.1 only.
export default defineConfig({
  plugins: [vue(), tailwindcss(), api],
  server: { host: '0.0.0.0', port: 7800, strictPort: true },
});
