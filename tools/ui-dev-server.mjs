// Serves ui/ (the Dynamic Island, the one page left) for development in a plain browser, with a mock of the Tauri
// API so it runs without the app: settings live in memory.
//     node tools/ui-dev-server.mjs [port]
import http from "node:http";
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "../ui");
const mock = fs.readFileSync(path.resolve(import.meta.dirname, "mock-tauri.js"));
const port = Number(process.argv[2] || 4173);
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".png": "image/png", ".svg": "image/svg+xml" };

http.createServer((req, res) => {
  let pathname = decodeURIComponent(new URL(req.url, "http://x").pathname);
  if (pathname === "/__mock__/tauri.js") { res.writeHead(200, { "content-type": "text/javascript" }); return res.end(mock); }
  if (pathname.endsWith("/")) pathname += "index.html";
  const file = path.join(root, pathname);
  if (!file.startsWith(root) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) { res.writeHead(404); return res.end("not found"); }
  const type = types[path.extname(file)] || "application/octet-stream";
  let body = fs.readFileSync(file);
  if (type === "text/html") {
    const scripts = '<script src="/__mock__/tauri.js"></script>';
    body = Buffer.from(String(body).replace("</head>", `${scripts}</head>`));
  }
  res.writeHead(200, { "content-type": type, "cache-control": "no-store" });
  res.end(body);
}).listen(port, () => console.log(`ui dev server on http://localhost:${port}/`));
