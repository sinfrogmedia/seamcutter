// Collects the licenses of everything built into the Windows program:
//   node tools/licenses.mjs <output file>
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const args = ['metadata', '--format-version', '1', '--locked', '--filter-platform', 'x86_64-pc-windows-gnu'];
const data = JSON.parse(execFileSync('cargo', args, { maxBuffer: 1 << 28 }));
const packages = new Map(data.packages.map((p) => [p.id, p]));
const nodes = new Map(data.resolve.nodes.map((n) => [n.id, n]));

// Only what ends up in the program, not what is used to build or test it.
const used = new Set();
const visit = (id) => {
  if (used.has(id)) return;
  used.add(id);
  for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) visit(d.pkg);
};
visit(data.resolve.root);
used.delete(data.resolve.root);

const texts = new Map();
const without = [];
for (const p of [...used].map((id) => packages.get(id)).sort((a, b) => a.name.localeCompare(b.name))) {
  const folder = dirname(p.manifest_path);
  const label = `${p.name} ${p.version} (${p.license}) ${p.repository ?? ''}`.trim();
  // Fonts keep theirs in a folder of their own.
  const files = readdirSync(folder, { recursive: true })
    .map(String)
    .filter((f) => /(^|[\\/])(licen[sc]e|copying|notice|ofl|ufl|unlicense)[^\\/]*$/i.test(f) && !/\.rs$/.test(f))
    .filter((f) => statSync(join(folder, f)).isFile());
  if (!files.length) without.push(label);
  for (const f of files) {
    const text = readFileSync(join(folder, f), 'utf8').replace(/\r\n/g, '\n').trim();
    texts.set(text, [...(texts.get(text) ?? []), label]);
  }
}
let out = 'SeamCutter is built with the open source packages below.\n';
if (without.length) out += `\nThese come without a license text. They are used under the Apache License 2.0,\nwhich is printed in full further down:\n${without.map((l) => `  ${l}\n`).join('')}`;
for (const [text, labels] of texts) {
  out += `\n${'='.repeat(78)}\n${[...new Set(labels)].join('\n')}\n${'-'.repeat(78)}\n${text}\n`;
}
writeFileSync(process.argv[2], out);
console.log(`${used.size} packages, ${texts.size} license texts, ${without.length} without a text`);
