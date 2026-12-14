import { defineConfig } from "vite";
import babel from "@babel/core";

const tsxTransform = (production) => ({
  name: "typescript-react-without-helper-process",
  enforce: "pre",
  async transform(code, id) {
    if (!/\.[cm]?[tj]sx?$/.test(id.split("?")[0])) return null;
    const environmentReplaced = code.replaceAll(
      "process.env.NODE_ENV",
      JSON.stringify(production ? "production" : "development"),
    );
    if (id.includes("node_modules"))
      return environmentReplaced === code
        ? null
        : { code: environmentReplaced, map: null };
    const result = await babel.transformAsync(code, {
      filename: id,
      babelrc: false,
      configFile: false,
      sourceMaps: true,
      plugins: [
        [
          "@babel/plugin-transform-typescript",
          { isTSX: id.split("?")[0].endsWith(".tsx"), allExtensions: true },
        ],
        [
          "@babel/plugin-transform-react-jsx",
          { runtime: "automatic", development: !production },
        ],
      ],
    });
    return result ? { code: result.code ?? code, map: result.map } : null;
  },
});

export default defineConfig(({ command }) => ({
  // Babel performs TS/TSX transforms without a native esbuild helper process.
  // TypeScript correctness is still checked separately by `tsc -b`.
  configLoader: "runner",
  plugins: [tsxTransform(command === "build")],
  esbuild: false,
  build: { minify: false },
  optimizeDeps: { noDiscovery: true, include: [] },
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  test: {
    environment: "jsdom",
    pool: "threads",
    setupFiles: "./src/test/setup.ts",
    css: true,
  },
}));
