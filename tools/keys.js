// Writes the keys from src/app/help.rs into docs/GUIDE.md and docs/cheat-sheet.html.
// Run it after changing them: node tools/keys.js
const fs = require('fs');
const source = fs.readFileSync('src/app/help.rs', 'utf8');
const list = source.slice(source.indexOf('LIST:'), source.indexOf('\n];'));
const groups = [...list.matchAll(/\n        "(.+?)",\n        &\[([\s\S]*?)\n        \]/g)].map(([, name, rows]) => ({
  name,
  rows: [...rows.matchAll(/\("(.+?)", "(.+?)"\)/g)].map((m) => [m[1], m[2]]),
}));
const between = (file, start, end, text) => {
  const old = fs.readFileSync(file, 'utf8');
  const [a, b] = [old.indexOf(start), old.indexOf(end)];
  if (a < 0 || b < 0) throw new Error(`${file} has no place for the keys`);
  fs.writeFileSync(file, old.slice(0, a + start.length) + '\n' + text + '\n' + old.slice(b));
};
const [start, end] = ['<!-- keys -->', '<!-- /keys -->'];
const table = (g) => `### ${g.name}\n\n| Press or do | What happens |\n| --- | --- |\n` + g.rows.map((r) => `| ${r[0]} | ${r[1]} |`).join('\n');
between('docs/GUIDE.md', start, end, '\n' + groups.map(table).join('\n\n') + '\n');
const sheet = (g) => `<section><h2>${g.name}</h2><table>\n` + g.rows.map((r) => `<tr><td>${r[0]}</td><td>${r[1]}</td></tr>`).join('\n') + '\n</table></section>';
between('docs/cheat-sheet.html', start, end, groups.map(sheet).join('\n'));
