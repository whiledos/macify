// Glass Lab: reports the shapes of every [data-glass] element to the compositor, which draws real
// glass under this transparent window, and binds the global glass controls to the settings store.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const win = window.__TAURI__.window.getCurrentWindow();

// ---- regions ----------------------------------------------------------------------------------
let queued = false;
let lastSent = "";

function collect() {
  return [...document.querySelectorAll("[data-glass]")].map((el) => {
    const r = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    const radius = Math.min(parseFloat(style.borderTopLeftRadius) || 0, r.width / 2, r.height / 2);
    const number = (name) => (el.dataset[name] !== undefined ? Number(el.dataset[name]) : undefined);
    return {
      x: r.left, y: r.top, width: r.width, height: r.height, radius,
      variant: el.dataset.variant || "regular",
      frost: number("frost"), adapt: number("adapt"),
      opacity: Number(style.opacity),
    };
  });
}

function send() {
  const regions = collect();
  const key = JSON.stringify(regions);
  if (key === lastSent) return;
  lastSent = key;
  invoke("glass_set_regions", { regions }).catch((error) => console.error("glass_set_regions", error));
}

function schedule() {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => { queued = false; send(); });
}

window.addEventListener("resize", schedule);
new ResizeObserver(schedule).observe(document.body);
setInterval(schedule, 1000); // layout that settles late (fonts); identical lists are not re-sent
window.addEventListener("beforeunload", () => invoke("glass_set_regions", { regions: [] }));

// ---- window controls --------------------------------------------------------------------------
document.getElementById("close").addEventListener("click", () => win.close());
document.getElementById("minimize").addEventListener("click", () => win.minimize());

// ---- the draggable blob -----------------------------------------------------------------------
{
  const blob = document.getElementById("blob");
  let drag = null;
  blob.addEventListener("pointerdown", (event) => {
    blob.setPointerCapture(event.pointerId);
    drag = { x: event.clientX, y: event.clientY, left: blob.offsetLeft, top: blob.offsetTop };
  });
  blob.addEventListener("pointermove", (event) => {
    if (!drag) return;
    blob.style.left = `${drag.left + event.clientX - drag.x}px`;
    blob.style.top = `${drag.top + event.clientY - drag.y}px`;
    schedule();
  });
  const end = () => { drag = null; };
  blob.addEventListener("pointerup", end);
  blob.addEventListener("pointercancel", end);
}

// ---- settings ---------------------------------------------------------------------------------
const set = (path, value) => invoke("settings_set", { path, value }).catch((error) => console.error(path, error));
const dark = window.matchMedia("(prefers-color-scheme: dark)");

function applySettings(settings) {
  const mode = settings.appearance.mode;
  const isDark = mode === "dark" || (mode === "auto" && dark.matches);
  document.documentElement.dataset.theme = isDark ? "dark" : "light";
  for (const button of document.querySelectorAll("#mode button")) {
    button.classList.toggle("on", button.dataset.mode === mode);
  }
  document.getElementById("clarity").value = settings.appearance.liquidGlass;
  document.getElementById("reduce").checked = settings.accessibility.reduceTransparency;
  document.getElementById("contrast").checked = settings.accessibility.increaseContrast;
  schedule();
}

for (const button of document.querySelectorAll("#mode button")) {
  button.addEventListener("click", () => set("appearance.mode", button.dataset.mode));
}
document.getElementById("clarity").addEventListener("input", (event) => set("appearance.liquidGlass", Number(event.target.value)));
document.getElementById("reduce").addEventListener("change", (event) => set("accessibility.reduceTransparency", event.target.checked));
document.getElementById("contrast").addEventListener("change", (event) => set("accessibility.increaseContrast", event.target.checked));
dark.addEventListener("change", () => invoke("settings_get").then(applySettings));

listen("settings:all", (event) => applySettings(event.payload));
invoke("settings_get").then(applySettings);
schedule();
