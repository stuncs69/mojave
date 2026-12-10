import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const upstream = resolve(process.argv[2] ?? process.env.UPSTREAM ?? "");
if (!process.argv[2] && !process.env.UPSTREAM) {
  console.error("usage: node generate.mjs <path to ascii-magic-art checkout> (or set UPSTREAM)");
  process.exit(2);
}
const out = resolve(here, "../../crates/mojave-theme/tests/reference");
const slugs = ["fuji-dawn-lake", "harbour-neon-skyline", "redwood-forest-light", "cliff-village-sea"];
const times = [0, 2.5, 11.75];
const LEVELS = "▁▂▃▄▅▆▇█";
const KEYS = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

mkdirSync(out, { recursive: true });
let total = 0;
for (const slug of slugs) {
  const mod = await import(pathToFileURL(join(upstream, "pieces", `${slug}.js`)).href);
  const palette = [];
  for (const k of KEYS) {
    if (mod.meta.palette[k] === undefined) break;
    palette.push(mod.meta.palette[k]);
  }
  for (const t of times) {
    const frame = mod.default()(t);
    const text = frame.text.split("\n");
    const color = frame.color.split("\n");
    const digits = text.map((row) => [...row].map((g) => LEVELS.indexOf(g)).join(""));
    const keys = color.map((row) => [...row].map((c) => KEYS.indexOf(c)).map((k) => KEYS[k]).join(""));
    const body = [palette.join(","), ...digits, ...keys].join("\n") + "\n";
    writeFileSync(join(out, `${slug}-${t}.txt`), body);
    total += body.length;
  }
}
console.log(`wrote ${slugs.length * times.length} references, ${total} bytes, to ${out}`);
