// The launcher's screens in an ordinary browser, with made-up data: npx vite --config tools/launcher-preview.config.mjs
// Only this PC can open it. ?ar shows it in Arabic, ?light in the light look. Never part of a build.
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const fake = `
const q = new URLSearchParams(location.search);
const answers = {
  state: { ready: true, version: "preview", language: q.has("ar") ? "ar" : "en", close_after_launch: false, dark_mode: !q.has("light"), streamer_mode: false, fullscreen: false, selected: 0, games: ["Tequila", "Vodka"].slice(q.has("one") ? 0 : q.has("two") ? 0 : 2, q.has("one") ? 1 : 2).map((port, index) => ({ index, name: port, port, kind: "exe", ready: true, plan: "", launches: 3, last_played: 0, favorite: false })), history: [], port: q.has("one") || q.has("two") ? 0 : null, port_dir: q.has("one") || q.has("two") ? "D:/Games/Tequila" : null, port_version: q.has("one") || q.has("two") ? "1.0" : null, engine_version: "", extras: [], game_open: false, data_dir: "" },
  home_info: { up: false, list: false, servers: 0, players: 0, news: [] },
  host_state: { there: true, setup: { name: "NextM RP", port: 30120, max: 32, who: "friends" }, ended: null, log: q.has("off") ? [] : ["05:24:13 sixm-server on 0.0.0.0:30120 (UDP/QUIC)", "05:24:13 anticheat: log", "05:24:15 #1 Player in"], now: q.has("off") ? null : { up: true, stopping: false, name: "NextM RP", port: 30120, max: 32, who: "everyone", players: 1, seconds: 3725, door: q.has("closed") ? "closed" : "open", listed: !q.has("closed"), not_listed: null } }, host_address: "1.2.3.4:30120",
  account_last: null, account_now: null, update_check: null,
};
window.__opened = [];
window.__TAURI_INTERNALS__ = {
  invoke: async (name, args) => {
    if (name === "open_page") { window.__opened.push(args.what); return null; }
    if (name in answers) return answers[name];
    if (/state/.test(name)) return answers.state;
    if (/featured|servers/.test(name)) return [];
    return null;
  },
  transformCallback: () => 0,
};`;

export default defineConfig({
  plugins: [react(), { name: "fake", transformIndexHtml: () => [{ tag: "script", children: fake, injectTo: "head-prepend" }] }],
  server: { host: "127.0.0.1", port: 4803, strictPort: true },
});
