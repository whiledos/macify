// Strings the Finder shows. Pure; tested by tools/tests/finder.test.mjs.

// "532 bytes", "4 KB", "1.2 MB": decimal units, same rule as macify-files::text::format_size.
export function fmtSize(bytes) {
  if (bytes < 1000) return bytes === 1 ? "1 byte" : `${bytes} bytes`;
  const units = ["KB", "MB", "GB", "TB", "PB"];
  let value = bytes / 1000, unit = 0;
  for (;;) {
    const shown = unit === 0 ? Math.round(value) : Math.round(value * 10) / 10;
    if (shown >= 1000 && unit + 1 < units.length) { value /= 1000; unit++; continue; }
    const text = unit === 0 ? String(shown) : shown.toFixed(1);
    return `${text.replace(/\.0$/, "")} ${units[unit]}`;
  }
}

const startOfDay = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();

// "Today at 14:05", "Yesterday at 21:14", "12 Oct 2025 at 18:22". `nowSeconds` is injectable for tests.
export function fmtDate(seconds, nowSeconds = Date.now() / 1000, locale = undefined) {
  if (!seconds) return "—";
  const d = new Date(seconds * 1000), now = new Date(nowSeconds * 1000);
  const days = Math.round((startOfDay(now) - startOfDay(d)) / 86400000);
  const time = d.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
  if (days === 0) return `Today at ${time}`;
  if (days === 1) return `Yesterday at ${time}`;
  return `${d.toLocaleDateString(locale, { day: "numeric", month: "short", year: "numeric" })} at ${time}`;
}

// The name as shown: without ".txt" when "Show all filename extensions" is off.
export function shownName(entry, showExtensions) {
  if (showExtensions || entry.isDir || !entry.ext) return entry.name;
  const tail = "." + entry.ext;
  return entry.name.toLowerCase().endsWith(tail) ? entry.name.slice(0, -tail.length) : entry.name;
}

// What the rename field selects first: the name without its extension.
export function stemLength(name, isDir) {
  const dot = name.lastIndexOf(".");
  return isDir || dot <= 0 ? name.length : dot;
}

export function baseName(path) {
  const trimmed = path.replace(/[\\/]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  return cut < 0 ? trimmed : trimmed.slice(cut + 1);
}

export function joinPath(dir, name) {
  return dir.endsWith("\\") ? dir + name : `${dir}\\${name}`;
}

export const samePath = (a, b) => a.replace(/[\\/]+$/, "").toLowerCase() === b.replace(/[\\/]+$/, "").toLowerCase();

// "3 items", "1 item"
export const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
