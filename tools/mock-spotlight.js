// Development stand-in for the spotlight_* commands (see ui-dev-server.mjs). Not shipped.
(() => {
  const mock = window.__TAURI_MOCK__;
  if (!mock) return;
  const names = ["Calculator", "Calendar", "Camera", "Chrome", "Code", "Discord", "Edge", "Excel", "Files", "Firefox", "Notepad", "Paint", "Photos", "Settings", "Spotify", "Terminal", "Word"];
  const icon = (label) => {
    const hue = [...label].reduce((s, c) => s + c.charCodeAt(0) * 7, 0) % 360;
    return "data:image/svg+xml;utf8," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><rect x="10" y="10" width="108" height="108" rx="26" fill="hsl(${hue},62%,52%)"/><text x="64" y="82" font-family="Segoe UI" font-size="56" font-weight="700" text-anchor="middle" fill="white">${label[0]}</text></svg>`);
  };
  const fuzzy = (q, n) => n.toLowerCase().includes(q.toLowerCase());
  const clips = ["https://example.com/a/very/long/link", "Meeting at 15:00 in room 4", "npm run build"];
  Object.assign(mock.handlers, {
    finder_icon: ({ path }) => icon(path.split(/[\\/]/).pop() || "?"),
    spotlight_apps: () => names.map((n) => ({ name: n, target: `shell:AppsFolder\\${n}` })),
    spotlight_query: ({ query, scope }) => {
      const q = query.trim();
      if (scope === "clipboard") return clips.filter((c) => !q || fuzzy(q, c)).map((c) => ({ kind: "clip", title: c, subtitle: `${c.length} characters`, target: c, icon: null, score: 0 }));
      if (!q) return [];
      const out = [];
      if (scope === "all" || scope === "apps") for (const n of names) if (fuzzy(q, n)) out.push({ kind: "app", title: n, subtitle: "Application", target: `shell:AppsFolder\\${n}`, icon: `shell:AppsFolder\\${n}`, score: n.toLowerCase().startsWith(q.toLowerCase()) ? 900 : 500 });
      if (scope === "all" || scope === "actions") for (const [id, t] of [["lock", "Lock Screen"], ["sleep", "Sleep"], ["appearance", "Toggle Dark Mode"]]) if (fuzzy(q, t)) out.push({ kind: "action", title: t, subtitle: "Action", target: id, icon: null, score: 400 });
      if ((scope === "all" || scope === "files") && q.length > 1) out.push({ kind: "file", title: `${q}-notes.txt`, subtitle: "C:\\Users\\me\\Documents", target: `C:\\Users\\me\\Documents\\${q}-notes.txt`, icon: `C:\\Users\\me\\Documents\\${q}-notes.txt`, score: 300 }, { kind: "folder", title: `${q} projects`, subtitle: "C:\\Users\\me\\Desktop", target: `C:\\Users\\me\\Desktop\\${q} projects`, icon: `C:\\Users\\me\\Desktop\\${q} projects`, score: 250 });
      return out.sort((a, b) => b.score - a.score);
    },
    spotlight_run: (args) => { window.__ran = args; },
    spotlight_hide: () => { window.__hidden = true; },
  });
})();
