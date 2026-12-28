import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { marked } from "marked";

const here = dirname(fileURLToPath(import.meta.url));
const repository = dirname(here);
const dist = join(repository, "dist");
const out = join(dist, "rewind");

const pages = [
  { source: "index.md", folder: "", root: "./" },
  { source: "privacy.md", folder: "privacy", root: "../" },
  { source: "terms.md", folder: "terms", root: "../" },
];
const files = {
  "site/site.css": "site.css",
  "rewind/assets/icon/rewind.svg": "icon.svg",
  "docs/images/wordmark-light.svg": "wordmark-light.svg",
  "docs/images/wordmark-dark.svg": "wordmark-dark.svg",
  "site/window.webp": "window.webp",
};

const template = readFileSync(join(here, "page.html"), "utf8");

rmSync(dist, { recursive: true, force: true });
for (const { source, folder, root } of pages) {
  const markdown = readFileSync(join(here, source), "utf8");
  const heading = markdown.match(/^# (.+)$/m)[1];
  const values = { title: folder ? `${heading} - rewind` : heading, root, content: marked.parse(markdown) };
  mkdirSync(join(out, folder), { recursive: true });
  writeFileSync(join(out, folder, "index.html"), template.replace(/\{\{(\w+)\}\}/g, (_, name) => values[name]));
}
for (const [from, to] of Object.entries(files)) cpSync(join(repository, from), join(out, to));
