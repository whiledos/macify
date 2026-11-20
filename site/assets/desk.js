// The live desktop at the top of macify.whiledo.xyz: the Dock magnifies with Macify's own fisheye (crates/macify-dock
// fisheye.rs, recovered from macOS 27's Dock), windows open from it and minimize back, Control Center and Spotlight
// work, and a piece of Liquid Glass (kit/liquid.js) bends the page behind it.
import { liquid } from "./liquid.js";

const desk = document.querySelector(".desk");
if (desk) {
  const $ = (s, root = desk) => root.querySelector(s);
  const $$ = (s, root = desk) => [...root.querySelectorAll(s)];
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;

  // ---- glass ----------------------------------------------------------------------------------------------------
  liquid($(".lens"), { strength: 1.1, blur: 0, zoom: 0.14 });
  $$(".cc .piece, .spot .bar, .menu, .ghost-glass").forEach((el) => liquid(el, { strength: 0.7, blur: 0.4 }));

  // the lens follows the pointer while it is held
  const lens = $(".lens");
  lens.addEventListener("pointerdown", (e) => {
    lens.setPointerCapture(e.pointerId);
    const box = desk.getBoundingClientRect(), r = lens.getBoundingClientRect();
    const dx = e.clientX - r.left, dy = e.clientY - r.top;
    const move = (ev) => {
      lens.style.left = `${Math.max(0, Math.min(box.width - r.width, ev.clientX - box.left - dx))}px`;
      lens.style.top = `${Math.max(34, Math.min(box.height - r.height - 90, ev.clientY - box.top - dy))}px`;
    };
    lens.addEventListener("pointermove", move);
    lens.addEventListener("pointerup", () => lens.removeEventListener("pointermove", move), { once: true });
  });

  // ---- clock --------------------------------------------------------------------------------------------------------
  const clock = $(".clock");
  const tick = () => { clock.textContent = new Date().toLocaleString("en-GB", { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }).replace(",", ""); };
  tick(); setInterval(tick, 15000);

  // ---- menus, Control Center, Spotlight: one open at a time ---------------------------------------------------------
  const panels = { apple: $("#m-apple"), cc: $(".cc"), spot: $(".spot") };
  const close = () => {
    Object.values(panels).forEach((p) => p.classList.remove("open"));
    $$(".mb [aria-expanded]").forEach((b) => b.setAttribute("aria-expanded", "false"));
  };
  const toggle = (name, button) => {
    const open = !panels[name].classList.contains("open");
    close();
    if (!open) return;
    panels[name].classList.add("open");
    button?.setAttribute("aria-expanded", "true");
    if (name === "spot") { spotInput.value = ""; search(""); setTimeout(() => spotInput.focus(), 20); }
  };
  $("#b-apple").addEventListener("click", (e) => { e.stopPropagation(); toggle("apple", e.currentTarget); });
  $("#b-cc").addEventListener("click", (e) => { e.stopPropagation(); toggle("cc", e.currentTarget); });
  $("#b-spot").addEventListener("click", (e) => { e.stopPropagation(); toggle("spot", e.currentTarget); });
  Object.values(panels).forEach((p) => p.addEventListener("click", (e) => e.stopPropagation()));
  document.addEventListener("click", close);
  document.addEventListener("keydown", (e) => {
    if ((e.altKey && e.code === "Space") || ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k")) { e.preventDefault(); toggle("spot"); }
    if (e.key === "Escape") close();
  });

  // Quit Macify: Windows comes back as it was
  const toast = $(".toast");
  $("#quit").addEventListener("click", () => { close(); toast.classList.add("open"); setTimeout(() => toast.classList.remove("open"), 3200); });

  // ---- Control Center ------------------------------------------------------------------------------------------------
  $$(".cc .tog").forEach((t) => t.addEventListener("click", () => {
    const on = t.getAttribute("aria-pressed") !== "true";
    t.setAttribute("aria-pressed", String(on));
    if (t.dataset.act === "dark") desk.classList.toggle("night", on);
    const status = t.closest(".piece").querySelector("small");
    if (status && t.dataset.on) status.textContent = on ? t.dataset.on : t.dataset.off;
  }));
  const island = $(".island");
  let volumeTimer = 0;
  $$(".cc input[type=range]").forEach((range) => {
    const paint = () => range.style.setProperty("--p", `${range.value}%`);
    paint();
    range.addEventListener("input", () => {
      paint();
      if (range.dataset.act === "bright") desk.style.setProperty("--dim", String((100 - range.value) / 160));
      if (range.dataset.act === "volume") {
        // the island shows the volume, as Macify's does instead of Windows' pop-up
        island.style.setProperty("--v", `${range.value}%`);
        island.classList.add("volume");
        clearTimeout(volumeTimer);
        volumeTimer = setTimeout(() => island.classList.remove("volume"), 1200);
      }
    });
  });

  // the island opens for Now Playing under the pointer
  island.addEventListener("pointerenter", () => island.classList.add("big"));
  island.addEventListener("pointerleave", () => island.classList.remove("big"));

  // ---- Spotlight: searches the documentation and the desktop's own actions ------------------------------------------
  const spotInput = $(".spot input");
  const list = $(".spot ul");
  const TOPICS = [
    ["Download Macify 1.0.5", "#download", "Action", "#30d158", "#248a3d"], ["Open Finder", "app:finder", "Application", "#5ac8fa", "#0a84ff"],
    ["Open Settings", "app:settings", "Application", "#c7c7cc", "#8e8e93"], ["Open Terminal", "app:terminal", "Application", "#48484a", "#1c1c1e"],
    ["Install Macify", "docs/#install", "Documentation"], ["First steps", "docs/#first-run", "Documentation"], ["Liquid Glass", "docs/#glass", "Documentation"],
    ["Dock", "docs/#dock", "Documentation"], ["Icon styles: Light, Dark, Clear, Tinted", "docs/#icons", "Documentation"], ["Menu bar", "docs/#menubar", "Documentation"],
    ["Control Center", "docs/#control-center", "Documentation"], ["Sound: devices and app levels", "docs/#sound", "Documentation"], ["Notifications", "docs/#notifications", "Documentation"],
    ["Dynamic Island", "docs/#island", "Documentation"], ["Mission Control", "docs/#mission", "Documentation"], ["Hot Corners", "docs/#corners", "Documentation"],
    ["App Switcher (Alt+Tab)", "docs/#switcher", "Documentation"], ["Tiling windows", "docs/#tiling", "Documentation"], ["Finder", "docs/#finder", "Documentation"],
    ["Spotlight", "docs/#spotlight", "Documentation"], ["Keyboard shortcuts", "docs/#shortcuts", "Documentation"], ["Your own icons", "docs/#custom-icons", "Documentation"],
    ["Troubleshooting", "docs/#troubleshooting", "Documentation"], ["Build from source", "docs/#build", "Documentation"], ["Source code", "https://git.whiledo.xyz/whileAI/macify", "Website"],
  ];
  const DOC = '<svg viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2" stroke-linecap="round"><path d="M7 3.5h7l4 4V20a.5.5 0 0 1-.5.5h-10A.5.5 0 0 1 7 20z"/><path d="M14 3.5V8h4M9.5 12.5h5M9.5 16h5"/></svg>';
  let hits = [], at = 0;
  const run = (hit) => {
    close();
    if (hit[1].startsWith("app:")) openApp(hit[1].slice(4));
    else location.href = hit[1];
  };
  const search = (q) => {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    hits = (words.length ? TOPICS.filter((t) => words.every((w) => t[0].toLowerCase().includes(w))) : TOPICS.slice(0, 6)).slice(0, 8);
    at = 0;
    list.innerHTML = hits.map((h, i) => `<li class="${i === 0 ? "on" : ""}" data-i="${i}"><i style="--a:${h[3] || "#ffb340"};--b:${h[4] || "#ff9500"}">${DOC}</i>${h[0]}<span>${h[2]}</span></li>`).join("");
  };
  spotInput.addEventListener("input", () => search(spotInput.value));
  spotInput.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      at = (at + (e.key === "ArrowDown" ? 1 : hits.length - 1)) % Math.max(1, hits.length);
      $$(".spot li").forEach((li, i) => li.classList.toggle("on", i === at));
    }
    if (e.key === "Enter" && hits[at]) run(hits[at]);
  });
  list.addEventListener("click", (e) => { const li = e.target.closest("li"); if (li) run(hits[Number(li.dataset.i)]); });

  // ---- the Dock ---------------------------------------------------------------------------------------------------------
  const dock = $(".dock");
  const tiles = $$(".dock > .tile, .dock > .sep", dock);
  // the tile size comes from the CSS (smaller on a phone)
  let TILE = Number(getComputedStyle(dock).getPropertyValue("--tile")) || 56;
  const GAP = 8, SEP = 19;
  addEventListener("resize", () => { TILE = Number(getComputedStyle(dock).getPropertyValue("--tile")) || 56; layout(); });
  // Macify's fisheye (fisheye.rs): every tile EDGE moves along a sine; a tile is as wide as its moved edges are apart
  const fish = (center, tile, large, size, amount) => {
    const reach = Math.sin((tile * 0.5 * Math.PI) / (size * 2));
    const scale = large > tile ? ((large - tile) * 0.5 / reach) * amount : 0;
    return (x) => { const d = x - center; return d <= -size ? x - scale : d >= size ? x + scale : x + Math.sin((d * Math.PI / size) * 0.5) * scale; };
  };
  let pointer = null, amount = 0, frame = 0;
  const layout = () => {
    const spans = tiles.map((t) => (t.classList.contains("sep") ? SEP : TILE + GAP));
    const rest = spans.reduce((a, b) => a + b, 0);
    // the Dock stays centred: where its tiles would rest is measured from its centre, which does not move
    const r = dock.getBoundingClientRect();
    const start = r.left + r.width / 2 - rest / 2;
    if (pointer != null) lastPointer = Math.max(0, Math.min(rest, pointer - start));
    const map = fish(lastPointer, TILE + GAP, (TILE + GAP) * 1.75, 190, amount);
    let x = 0;
    tiles.forEach((t, i) => {
      const w = map(x + spans[i]) - map(x);
      x += spans[i];
      if (t.classList.contains("sep")) { t.style.margin = `0 ${Math.max(0, (w - 1) / 2)}px 2px`; return; }
      t.style.width = `${w}px`;
      const icon = t.querySelector(".icon");
      const side = (w * TILE) / (TILE + GAP);
      icon.style.width = icon.style.height = `${side}px`;
    });
  };
  let lastPointer = 0;
  const animate = () => {
    const target = pointer == null ? 0 : 1;
    amount += (target - amount) * (still ? 1 : 0.22);
    if (Math.abs(target - amount) < 0.002) amount = target;
    layout();
    frame = amount !== target ? requestAnimationFrame(animate) : 0;
  };
  dock.addEventListener("pointermove", (e) => { pointer = e.clientX; if (!frame) frame = requestAnimationFrame(animate); else layout(); });
  dock.addEventListener("pointerleave", () => { pointer = null; if (!frame) frame = requestAnimationFrame(animate); });
  layout();

  // ---- windows ------------------------------------------------------------------------------------------------------------
  let top = 13;
  const iconOf = (name) => $(`.dock .tile[data-app="${name}"] .icon`);
  const fly = (win, name, opening) => {
    // from (or into) its Dock icon: the window shrinks toward the icon, as Macify's Scale effect
    const icon = iconOf(name).getBoundingClientRect(), r = win.getBoundingClientRect();
    const dx = icon.left + icon.width / 2 - (r.left + r.width / 2), dy = icon.top - r.bottom;
    const away = `translate(${dx}px, ${dy}px) scale(${Math.max(0.06, icon.width / r.width)})`;
    if (opening) {
      win.style.transition = "none";
      win.style.transform = away;
      win.classList.remove("closed");
      win.getBoundingClientRect();
      win.style.transition = "";
      win.style.transform = "";
    } else {
      win.style.transform = away;
      win.classList.add("closed");
    }
  };
  const front = (win) => { win.style.zIndex = String(++top); };
  function openApp(name) {
    const win = $(`.win[data-app="${name}"]`);
    const tile = $(`.dock .tile[data-app="${name}"]`);
    if (!win) return;
    if (!win.classList.contains("closed")) { front(win); return; }
    const icon = tile.querySelector(".icon");
    icon.classList.remove("bounce"); void icon.offsetWidth; icon.classList.add("bounce");
    setTimeout(() => { tile.classList.add("running"); front(win); fly(win, name, true); if (name === "terminal") type(); }, still ? 0 : 380);
  }
  $$(".dock .tile[data-app]").forEach((tile) => tile.addEventListener("click", () => {
    const name = tile.dataset.app;
    const win = $(`.win[data-app="${name}"]`);
    if (win && !win.classList.contains("closed") && Number(win.style.zIndex) === top) fly(win, name, false); // in front: minimize
    else openApp(name);
  }));
  $$(".dock .tile[data-href]").forEach((tile) => tile.addEventListener("click", () => {
    const icon = tile.querySelector(".icon");
    icon.classList.remove("bounce"); void icon.offsetWidth; icon.classList.add("bounce");
    setTimeout(() => { location.href = tile.dataset.href; }, 500);
  }));
  $(".dock .tile[data-act=spot]").addEventListener("click", (e) => { e.stopPropagation(); toggle("spot"); });
  $(".dock .tile[data-act=trash]").addEventListener("click", (e) => { const icon = e.currentTarget.querySelector(".icon"); icon.classList.remove("bounce"); void icon.offsetWidth; icon.classList.add("bounce"); });

  $$(".win").forEach((win) => {
    const name = win.dataset.app;
    win.addEventListener("pointerdown", () => front(win));
    win.querySelector("[data-light=close]")?.addEventListener("click", () => { win.classList.add("closed"); win.style.transform = "scale(0.94)"; $(`.dock .tile[data-app="${name}"]`).classList.remove("running"); });
    win.querySelector("[data-light=min]")?.addEventListener("click", () => fly(win, name, false));
    const handle = win.querySelector(".drag");
    handle.addEventListener("pointerdown", (e) => {
      handle.setPointerCapture(e.pointerId);
      const box = desk.getBoundingClientRect(), r = win.getBoundingClientRect();
      const dx = e.clientX - r.left, dy = e.clientY - r.top;
      win.style.transition = "none";
      const move = (ev) => {
        win.style.left = `${Math.max(-r.width * 0.6, Math.min(box.width - r.width * 0.4, ev.clientX - box.left - dx))}px`;
        win.style.top = `${Math.max(30, Math.min(box.height - 80, ev.clientY - box.top - dy))}px`;
      };
      handle.addEventListener("pointermove", move);
      handle.addEventListener("pointerup", () => { handle.removeEventListener("pointermove", move); win.style.transition = ""; }, { once: true });
    });
  });

  // the Terminal types what the setup does
  const out = $(".term pre");
  const LINES = [
    ['PS C:\\Users\\you> ', '.\\Macify-1.0.5.exe'],
    ["", "Installing Macify for you (no administrator rights)"],
    ["<b>✓</b> ", "Macify and its watchdog"],
    ["<b>✓</b> ", "SF Pro Text"],
    ["<b>✓</b> ", "WebView2 is already here"],
    ["", "<em>Starting Macify: the taskbar steps aside.</em>"],
    ["PS C:\\Users\\you> ", ""],
  ];
  let typing = 0;
  function type() {
    clearTimeout(typing);
    let line = 0, char = 0, done = "";
    const step = () => {
      if (line >= LINES.length) return;
      const [head, body] = LINES[line];
      if (char === 0) done += head;
      if (body.startsWith("<em>")) { done += body + "\n"; line++; char = 0; }
      else if (char < body.length) { done += body[char++]; }
      else { done += "\n"; line++; char = 0; }
      out.innerHTML = done + '<span class="caret">▍</span>';
      typing = setTimeout(step, line === 0 ? 45 : char === 0 ? 260 : 18);
    };
    out.innerHTML = "";
    step();
  }
}
