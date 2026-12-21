// Copies Anchor build output (target/) into src/lib/idl/generated/.
// Run after `anchor build`. Does not touch the hand-written src/lib/idl/blink_bounties.ts.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src", "lib", "idl", "generated");
const sources = [
  { from: join(root, "target", "idl", "blink_bounties.json"), to: join(outDir, "blink_bounties.json") },
  { from: join(root, "target", "types", "blink_bounties.ts"), to: join(outDir, "blink_bounties.ts") },
];

const missing = sources.filter((s) => !existsSync(s.from));
if (missing.length > 0) {
  console.error("idl:sync failed - missing Anchor build output:");
  for (const m of missing) console.error(`  - ${m.from}`);
  console.error("Run `anchor build` first, then re-run `npm run idl:sync`.");
  process.exit(1);
}

mkdirSync(outDir, { recursive: true });
for (const { from, to } of sources) {
  if (to.endsWith(".ts")) {
    const header = "// generated - do not edit. Source: target/types/blink_bounties.ts (npm run idl:sync)\n";
    writeFileSync(to, header + readFileSync(from, "utf8"));
  } else {
    copyFileSync(from, to);
  }
  console.log(`synced ${from.replace(root + "/", "")} -> ${to.replace(root + "/", "")}`);
}
