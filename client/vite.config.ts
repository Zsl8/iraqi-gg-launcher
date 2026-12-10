import { defineConfig } from 'vite'
import { fileURLToPath } from 'node:url'

// IRAQI_BRAND picks the look (logo, colors, texts) from ../brands/<brand>. Default: iraqi.
const brand = process.env.IRAQI_BRAND || 'iraqi'
const brandDir = fileURLToPath(new URL(`../brands/${brand}`, import.meta.url))

export default defineConfig({
  clearScreen: false,
  resolve: { alias: { '@brand': brandDir } },
  server: { port: 1420, strictPort: true, fs: { allow: ['..'] } },
  build: { target: 'es2022', cssMinify: true },
})
