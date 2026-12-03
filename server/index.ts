// Production entry for a source checkout: npm run build && npm start
// Binds to 127.0.0.1 only; reaching it from other devices is up to you (a tunnel or reverse proxy).
import { DEFAULT_HOST, DEFAULT_PORT } from './config.ts';
import { startHub } from './hub.ts';

await startHub();
console.log(`Alweice Agent Hub: http://${DEFAULT_HOST}:${DEFAULT_PORT}`);
