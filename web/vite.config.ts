import { defineConfig } from "vite";
import { getThemeScript } from "@cofob2/design-system-css";
import { svelte } from "@sveltejs/vite-plugin-svelte";
export default defineConfig({
  plugins: [
    svelte(),
    {
      name: "theme",
      generateBundle() {
        this.emitFile({ type: "asset", fileName: "theme.js", source: getThemeScript() });
      },
      configureServer(server) {
        server.middlewares.use("/theme.js", (_req, res) => {
          res.setHeader("Content-Type", "text/javascript");
          res.end(getThemeScript());
        });
      },
    },
  ],
  server: {
    proxy: Object.fromEntries(
      ["/api", "/transfer", "/public", "/auth", "/oauth"].map((p) => [p, "http://127.0.0.1:8080"]),
    ),
  },
});
