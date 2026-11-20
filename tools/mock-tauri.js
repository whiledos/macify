// Development stand-in for window.__TAURI__ (see ui-dev-server.mjs). Not shipped.
(() => {
  const defaults = {
    version: 1,
    general: { openAtLogin: false, language: "auto", interfaceSounds: true, replaceSystemNotifications: true },
    appearance: { mode: "dark", liquidGlass: 0, accentColor: "#7f9db9", syncWindowsTheme: false },
    accessibility: { reduceTransparency: false, increaseContrast: false },
    dock: { size: 1, magnification: 1.7, hoverRange: 170, spacing: 14, frost: 0.1, labels: true, indicators: true, bounce: true, reducedMotion: false, windowEffects: true, windowEffectMs: 380, magnificationEnabled: true, autohide: false, showRecents: true, minimizeEffect: "genie", finderApp: "macify", iconStyle: "default", iconGlass: false, iconTinted: false, iconTintHue: 210, iconTintSaturation: 0.55 },
    island: { hideIdle: false, hidePopup: true, showCalls: true, showInFullscreen: false, glow: true, explicitBadge: true, compactStyle: "inline" },
    spotlight: { enabled: true, hotkey: "altSpace", searchFiles: true, clipboardHistory: false, appsView: true },
    finder: { defaultView: "list", newWindow: "home", showHidden: false, showExtensions: true, foldersOnTop: true, showPathBar: false, showStatusBar: false, showTagsInSidebar: true, iconSize: 1 },
  };
  let settings = structuredClone(defaults);
  const listeners = {};
  const emit = (name, payload) => (listeners[name] || []).forEach((f) => f({ payload }));
  const handlers = {
    settings_get: () => settings,
    settings_set: ({ path, value }) => {
      const keys = path.split(".");
      let node = settings;
      for (const key of keys.slice(0, -1)) node = node[key];
      node[keys.at(-1)] = value;
      emit("settings:all", settings);
      return settings;
    },
    settings_reset: ({ section }) => { settings[section] = structuredClone(defaults[section]); emit("settings:all", settings); return settings; },
    system_info: () => ({ device: "DESKTOP-MACIFY", os: "Windows 11 Pro 25H2 (build 26200)", cpu: "AMD Ryzen 7 7800X3D", gpu: "NVIDIA GeForce RTX 4070", memory: "32 GB", uptime: "3 h 5 min" }),
    app_info: () => ({ name: "Macify", version: "1.0.5" }),
    center_history: () => {
      // a fixed moment, like the real history: the list does not change between polls
      const now = (globalThis.__mockNow ??= Math.floor(Date.now() / 1000));
      return [
        { time: now - 20, app: "x", appName: "PingUA", title: "PingUA · Check notifications", body: "Notifications work. This is a check, not a real alarm." },
        { time: now - 600, app: "x", appName: "Discord", title: "vexar", body: "Are you coming to the call? We are waiting for you in the main channel." },
        { time: now - 7200, app: "", appName: "Macify", title: "Macify", body: "The taskbar was put back after the last run ended unexpectedly." },
      ];
    },
    center_clear: () => {}, center_hide: () => {}, center_notes_get: () => "Buy milk\nCall Alex", center_notes_set: () => {},
    finder_icon: () => null,
    finder_open_terminal: () => {},
    sound_state: () => (globalThis.__sound ??= {
      outputs: [
        { id: "o1", name: "Speakers (Realtek(R) Audio)", default: true, kind: "speaker" },
        { id: "o2", name: "Headphones (WH-1000XM5)", default: false, kind: "headphones" },
        { id: "o3", name: "LG ULTRAGEAR (NVIDIA High Definition Audio)", default: false, kind: "display" },
      ],
      inputs: [{ id: "i1", name: "Microphone (Realtek(R) Audio)", default: true, kind: "microphone" }, { id: "i2", name: "Headset Microphone (WH-1000XM5)", default: false, kind: "microphone" }],
      volume: 0.46, muted: false, peak: 0.3, micVolume: 0.8, micMuted: false,
      apps: [
        { key: "C:\\Spotify\\Spotify.exe", name: "Spotify", volume: 0.7, muted: false, peak: 0.55, active: true },
        { key: "C:\\Discord\\Discord.exe", name: "Discord", volume: 1, muted: false, peak: 0.2, active: true },
        { key: "C:\\Firefox\\firefox.exe", name: "Firefox", volume: 0.35, muted: true, peak: 0, active: false },
        { key: "", name: "System Sounds", volume: 1, muted: false, peak: 0, active: false },
      ],
    }),
    sound_set_default: ({ id }) => { const s = globalThis.__sound; for (const list of [s.outputs, s.inputs]) if (list.some((d) => d.id === id)) list.forEach((d) => { d.default = d.id === id; }); },
    sound_set_volume: ({ level, input }) => { if (input) globalThis.__sound.micVolume = level; else globalThis.__sound.volume = level; },
    sound_set_mute: ({ muted, input }) => { if (input) globalThis.__sound.micMuted = muted; else globalThis.__sound.muted = muted; },
    sound_set_app_volume: ({ key, level }) => { const app = globalThis.__sound.apps.find((a) => a.key === key); if (app) app.volume = level; },
    sound_set_app_mute: ({ key, muted }) => { const app = globalThis.__sound.apps.find((a) => a.key === key); if (app) app.muted = muted; },
    sound_fit: () => {}, sound_hide: () => {}, sound_settings: () => {},
    glass_set_regions: ({ regions }) => { window.__glassRegions = regions; },
  };
  window.__TAURI_MOCK__ = { handlers, emit, settings: () => settings };
  window.__TAURI__ = {
    core: { invoke: (cmd, args) => Promise.resolve(handlers[cmd]?.(args)) },
    event: { listen: (name, fn) => { (listeners[name] ||= []).push(fn); return Promise.resolve(() => {}); } },
    window: { getCurrentWindow: () => ({ close() {}, minimize() {}, toggleMaximize() {}, startDragging() {}, setTitle(t) { document.title = t; return Promise.resolve(); } }) },
  };
  const style = document.createElement("style");
  // a stand-in desktop with some shapes, so the glass has something to show; `?shot` leaves it transparent, for
  // screenshots of a window to put on the website
  // (`?shot&warm`: the website's warm Golden Gate gradient, for glass panels that need something behind them)
  const desk = location.search.includes("warm") ? "html { background: linear-gradient(160deg, #f6a15b 0%, #e2715f 26%, #8d5a9e 58%, #2c3a72 100%) fixed; }"
    : location.search.includes("shot") ? "html { background: transparent; }" : `html { background: radial-gradient(circle at 12% 30%, #f0a35b 0 9%, transparent 9.5%), radial-gradient(circle at 18% 78%, #4fb3ff 0 12%, transparent 12.5%), linear-gradient(135deg, #2b4a6b, #6d4b8c 60%, #c07a5a); }`;
  style.textContent = `${desk}
    [data-glass] { backdrop-filter: blur(14px) saturate(1.5); }`;
  document.head.append(style);
})();
