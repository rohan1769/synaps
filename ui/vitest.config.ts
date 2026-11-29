import { defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config";

export default mergeConfig(
  viteConfig,
  defineConfig({
    test: {
      environment: "jsdom",
      environmentOptions: { jsdom: { pretendToBeVisual: true } },
      setupFiles: ["src/test/setup.ts"],
      testTimeout: 60_000,
    },
  }),
);
