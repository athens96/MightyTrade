import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import pkg from './package.json' with { type: 'json' }

// Use the same origin for the frontend and the local API (SameSite=Strict cookies).
// Prod: nginx does the same (see deploy/nginx.conf).
export default defineConfig({
  plugins: [react()],
  define: {
    __APP_VERSION__: JSON.stringify(pkg.version),
  },
  // Charting, research, accounts and strategy pages load on demand.
  build: { chunkSizeWarningLimit: 600 },
  server: {
    port: 5173,
    proxy: { '/api': 'http://127.0.0.1:5001' },
  },
})
