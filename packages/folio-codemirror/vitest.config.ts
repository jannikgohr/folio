import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    environment: 'happy-dom',
    setupFiles: ['src/test/setup.ts'],
    // V8 collects late when nothing presses it, and a long property run
    // then grows to gigabytes while it holds a few dozen megabytes.
    poolOptions: { forks: { execArgv: ['--max-old-space-size=512'] } }
  }
});
