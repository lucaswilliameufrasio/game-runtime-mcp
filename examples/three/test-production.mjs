import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";

const assets = await readdir(new URL("./dist/assets/", import.meta.url));
for (const asset of assets.filter((name) => name.endsWith(".js"))) {
  const text = await readFile(new URL(`./dist/assets/${asset}`, import.meta.url), "utf8");
  assert.doesNotMatch(text, /runtime_id|bridge settings|pairing code|GAME_RUNTIME_TOKEN|new WebSocket/);
}
assert.ok(assets.some((name) => name.endsWith(".js")));
console.log("Production JavaScript excludes the runtime adapter and pairing UI");
