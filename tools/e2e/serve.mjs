// Static server for web/ + /api proxy to backend (avoids Caddy internal-CA in browsers).
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";

const WEB_DIR = join(process.cwd(), "..", "..", "web", "dist"); // React production build
const API_TARGET = process.env.API_TARGET || "http://127.0.0.1:8080";
const MIME = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript" };

createServer(async (req, res) => {
  const url = new URL(req.url, "http://localhost");
  if (url.pathname.startsWith("/api/")) {
    const target = new URL(url.pathname + url.search, API_TARGET);
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = Buffer.concat(chunks);
    try {
      const upstream = await fetch(target, {
        method: req.method,
        headers: { "content-type": req.headers["content-type"] || "application/json",
                   authorization: req.headers["authorization"] || "" },
        body: body.length ? body : undefined,
      });
      res.writeHead(upstream.status, { "content-type": upstream.headers.get("content-type") || "application/json" });
      res.end(Buffer.from(await upstream.arrayBuffer()));
    } catch (e) {
      res.writeHead(502, { "content-type": "application/json" });
      res.end(JSON.stringify({ code: "bad_gateway", message: String(e) }));
    }
    return;
  }
  const path = normalize(join(WEB_DIR, url.pathname === "/" ? "index.html" : url.pathname));
  if (!path.startsWith(WEB_DIR)) { res.writeHead(403); return res.end(); }
  try {
    const data = await readFile(path);
    res.writeHead(200, { "content-type": MIME[extname(path)] || "application/octet-stream" });
    res.end(data);
  } catch { res.writeHead(404); res.end("not found"); }
}).listen(4173, "127.0.0.1", () => console.log("e2e web on http://127.0.0.1:4173"));
