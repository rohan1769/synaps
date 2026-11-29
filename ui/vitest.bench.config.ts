import { defineConfig } from "vitest/config";

// Graph benchmarks (not part of `pnpm test`): `GRAPH_BENCH_DIR=… pnpm bench:graph`.
export default defineConfig({
  test: { environment: "jsdom", include: ["bench/**/*.bench.ts"], testTimeout: 600_000 },
});
