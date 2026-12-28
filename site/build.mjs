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

const messages = JSON.parse(readFileSync(join(here, "locales", "en.json"), "utf8"));
const template = readFileSync(join(here, "page.html"), "utf8");

rmSync(dist, { recursive: true, force: true });
for (const { source, folder, root } of pages) {
  const markdown = readFileSync(join(here, source), "utf8");
  const heading = markdown.match(/^# (.+)$/m)[1];
  const title = folder ? messages.pageTitle.replace("{page}", heading) : heading;
  const page = template
    .replaceAll("{{root}}", root)
    .replace(/data-message="(\w+)"([^>]*)>/g, (_, key, rest) => `${rest.trim()}>${messages[key]}`)
    .replace("<title></title>", () => `<title>${title}</title>`)
    .replace("<main></main>", () => `<main>\n${marked.parse(markdown)}</main>`);
  mkdirSync(join(out, folder), { recursive: true });
  writeFileSync(join(out, folder, "index.html"), page);
}
for (const [from, to] of Object.entries(files)) cpSync(join(repository, from), join(out, to));
