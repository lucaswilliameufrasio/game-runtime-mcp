import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { appendFile, chmod, copyFile, cp, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { chromium } from "@playwright/test";
import { createServer as createVite } from "vite";

const godot = process.env.GODOT_BIN;
if (!godot) {
  throw new Error("Set GODOT_BIN to a Godot editor executable and run in a graphical session (or xvfb-run on Linux)");
}
const repository = fileURLToPath(new URL("../../", import.meta.url));
const scratch = await mkdtemp(join(tmpdir(), "game-runtime-e2e-"));
const threeRoot = join(scratch, "three");
const godotRoot = join(scratch, "godot");
const mcpBin = process.env.GAME_RUNTIME_MCP_BIN ?? resolve(repository, "target", "debug", process.platform === "win32" ? "game-runtime-mcp.exe" : "game-runtime-mcp");
const threeToken = randomBytes(32).toString("hex");
const godotToken = randomBytes(32).toString("hex");
let child;
let vite;
let browser;
let client;
let passed = false;
const displayEnvironment = allowedEnvironment(["DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR"]);

try {
  await mkdir(threeRoot);
  await mkdir(godotRoot);
  for (const [engine, directory] of [["three", threeRoot], ["godot", godotRoot]]) {
    const from = join(repository, "examples", engine);
    await cp(join(from, "scenarios"), join(directory, "scenarios"), { recursive: true });
    await copyFile(join(from, "game-runtime.toml"), join(directory, "game-runtime.toml"));
    await writeFile(join(directory, "scenarios", "failure.json"), JSON.stringify({
      version: 1, reset_before: true, reset_after: true, capture_on_failure: true,
      steps: [{ kind: "assert", condition: { field: "health", equals: 99 } }],
    }));
  }
  for (const file of ["project.godot", "vault.tscn", "vault.gd", "export_presets.cfg"]) {
    await copyFile(join(repository, "examples", "godot", file), join(godotRoot, file));
  }
  await cp(join(repository, "adapters", "godot", "addons"), join(godotRoot, "addons"), { recursive: true });
  const managedName = process.platform === "win32" ? "godot.exe" : "godot";
  const managed = join(godotRoot, managedName);
  await copyFile(godot, managed);
  if (process.platform !== "win32") {
    await chmod(managed, 0o755);
  }
  const godotConfig = join(godotRoot, "game-runtime.toml");
  await appendFile(godotConfig, `\n[profiles.visitor]\nexecutable = "${managedName}"\nrole = "test_player"\nargs = ["--max-fps", "120", "--audio-driver", "Dummy"]\n`);

  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address();
  const closed = once(server, "close");
  server.close();
  await closed;
  const address = `127.0.0.1:${port}`;
  const bridgeURL = `ws://${address}/runtime`;
  vite = await createVite({ server: { host: "127.0.0.1", port: 0, strictPort: true }, clearScreen: false });
  await vite.listen();
  const browserPort = vite.httpServer.address().port;
  const threeConfig = join(threeRoot, "game-runtime.toml");
  const config = await readFile(threeConfig, "utf8");
  await writeFile(threeConfig, config.replace("127.0.0.1:5173", `127.0.0.1:${browserPort}`));
  const transport = new StdioClientTransport({
    command: mcpBin,
    args: ["serve", "--bind", address, "--config", threeConfig, "--config", godotConfig],
    env: {
      THREE_VAULT_TOKEN: threeToken, GODOT_VAULT_TOKEN: godotToken,
      ...displayEnvironment,
    },
    stderr: "inherit",
  });
  client = new Client({ name: "game-runtime-e2e", version: "1.0.0" });
  await client.connect(transport);
  const tools = await client.listTools();
  assert.ok(tools.tools.some(({ name, outputSchema }) => name === "game_capture_screenshot" && outputSchema));
  child = spawn(godot, ["--path", godotRoot, "--max-fps", "120", "--audio-driver", "Dummy"], {
    env: {
      ...allowedEnvironment(["PATH", "HOME", "USERPROFILE", "SystemRoot", "TMPDIR", "TMP", "TEMP"]),
      ...displayEnvironment, GAME_RUNTIME_DEV: "1", GAME_RUNTIME_INSTANCE: "godot-e2e", GAME_RUNTIME_ROLE: "client",
      GAME_RUNTIME_URL: bridgeURL, GAME_RUNTIME_TOKEN: godotToken,
    },
    stdio: ["ignore", "inherit", "inherit"],
  });
  await once(child, "spawn");
  browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_BIN,
    args: ["--enable-webgl", "--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader"],
  });
  const page = await browser.newPage({ viewport: { width: 1050, height: 840 } });
  page.on("pageerror", (error) => console.error("Browser page error:", error.message));
  const origin = `http://127.0.0.1:${browserPort}`;
  await page.goto(`${origin}/`);
  const { data: pairing } = await call("game_create_browser_pairing", { project_id: "three-vault", origin });
  await page.locator("input[name=bridge]").fill(bridgeURL);
  await page.locator("input[name=pairing]").fill(pairing.code);
  await page.getByRole("button", { name: "Connect" }).click();
  await page.locator("output").filter({ hasText: "connected ·" }).waitFor({ timeout: 15000 });
  await call("game_wait_until_ready", { runtime_id: "godot-e2e", timeout_ms: 15000 });

  const { data: { instances } } = await call("game_list_instances", {});
  assert.equal(instances.length, 2);
  const resources = await client.listResources();
  assert.ok(resources.resources.some(({ uri }) => uri === "game://artifacts/three-vault"));

  for (const { runtime_id, project_id, engine } of instances) {
    const target = { runtime_id };
    const { data: capabilities } = await call("game_get_capabilities", target);
    assert.ok(capabilities.capabilities.includes("screenshot"));
    const { data: initial } = await call("game_get_state", { ...target, fields: ["health", "completed"] });
    assert.deepEqual(initial.fields, { health: 3, completed: false });
    const { data: seeded } = await call("game_set_random_seed", { ...target, seed: 1234 });
    assert.equal(seeded.seed, 1234);
    const { data: entity } = await call("game_inspect_entity", { ...target, entity_id: "relay" });
    assert.equal(entity.entity.world_position[0], 3);
    const { data: entities } = await call("game_list_entities", { ...target, component: "interactable", limit: 1 });
    assert.equal(entities.entities.length, 1);
    assert.equal(entities.next_offset, 1);
    const { data: image, content } = await call("game_capture_screenshot", { ...target, max_width: 640, max_height: 360 });
    assert.deepEqual([image.width, image.height], [640, 360]);
    const native = content.find((item) => item.type === "image");
    assert.equal(native?.mimeType, "image/png");
    assert.equal(Buffer.from(native.data, "base64").subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
    const saved = await client.readResource({ uri: `game://artifacts/${project_id}/${image.artifact.id}` });
    assert.equal(saved.contents[0].mimeType, "image/png");
    assert.equal(saved.contents[0].blob, native.data);

    if (engine === "three") {
      await page.locator("h1").click();
      await page.keyboard.down("d");
      await page.waitForTimeout(160);
      await page.keyboard.up("d");
      const { data } = await call("game_get_state", target);
      assert.ok(data.fields.player_x > 0, "real keyboard input moved the browser player");
    }
    const passed = await finish((await call("game_run_scenario", { ...target, scenario_id: "objective" })).data);
    assert.equal(passed.state, "passed", JSON.stringify(passed));
    const { data: report } = await call("game_generate_test_report", { project_id, report_id: passed.report.id });
    assert.equal(report.steps.length, 7);
    assert.equal(report.scenario.seed, 1234);
    assert.equal(report.steps[3].outcome.value.observed, 2);
    assert.equal(report.steps[4].outcome.value.observed, true);
    assert.equal(report.steps[5].outcome.value.source, "measured");
    const before = report.steps[0].outcome.value.artifact.id;
    const after = report.steps[6].outcome.value.artifact.id;
    const { data: difference } = await call("game_compare_screenshots", { project_id, before, after });
    assert.ok(difference.changed_pixels > 50, JSON.stringify(difference));
    const replay = await finish((await call("game_replay_scenario", { ...target, report_id: passed.report.id })).data);
    assert.equal(replay.state, "passed", JSON.stringify(replay));
    const { data: replayReport } = await call("game_generate_test_report", { project_id, report_id: replay.report.id });
    const replayAfter = replayReport.steps[6].outcome.value.artifact.id;
    const { data: repeat } = await call("game_compare_screenshots", { project_id, before: after, after: replayAfter });
    assert.equal(repeat.changed_pixels, 0, JSON.stringify(repeat));
    const { data: logs } = await call("game_get_logs", target);
    assert.ok(logs.entries.some((entry) => entry.level === "warn" && entry.message.includes("Sentinel")));
    const { data: started } = await call("game_start_profile", { ...target, duration_ms: 900, interval_ms: 250 });
    const profileId = { profile_id: started.profile_id };
    let summary = started;
    const deadline = Date.now() + 8000;
    while (!summary.finished_at_ms) {
      assert.ok(Date.now() < deadline, "profile did not finish");
      await delay(200);
      summary = (await call("game_get_profile_summary", profileId)).data;
    }
    assert.ok(summary.batches >= 2, JSON.stringify(summary));
    assert.ok(summary.metrics.draw_calls.p95 > 0, JSON.stringify(summary.metrics));
    const failed = await finish((await call("game_run_scenario", { ...target, scenario_id: "failure" })).data);
    assert.equal(failed.state, "failed");
    const { data: failedReport } = await call("game_generate_test_report", { project_id, report_id: failed.report.id });
    assert.equal(failedReport.steps[0].outcome.value.observed, 3);
    assert.ok(failedReport.failure_screenshot?.artifact);
    console.log(`${engine}: playable objective, native PNG, ${difference.changed_pixels} changed pixels, replay identical, logs, profile and failure evidence verified`);
  }

  const { data: launch } = await call("game_spawn_test_client", { project_id: "godot-vault", profile: "visitor" });
  const { data: testClient } = await call("game_wait_until_ready", { runtime_id: launch.launch_id, timeout_ms: 15000 });
  assert.equal(testClient.role, "test_player");
  const group = await finish((await call("game_run_multiplayer_scenario", {
    project_id: "godot-vault", scenario_id: "two-couriers",
    participants: { courier: "godot-e2e", visitor: testClient.runtime_id },
  })).data);
  assert.equal(group.state, "passed", JSON.stringify(group));
  const { data: groupReport } = await call("game_get_multiplayer_report", { project_id: "godot-vault", report_id: group.report.id });
  assert.equal(groupReport.rounds[2].courier.outcome.value.observed, false);
  assert.equal(groupReport.rounds[2].visitor.outcome.value.observed, true);
  const { data: restarted } = await call("game_restart", { launch_id: launch.launch_id });
  assert.notEqual(restarted.launch_id, launch.launch_id);
  await call("game_wait_until_ready", { runtime_id: restarted.launch_id, timeout_ms: 15000 });
  await call("game_disconnect_test_client", { launch_id: restarted.launch_id });
  console.log("Managed test-client restart/stop and three same-project barrier rounds verified");

  const pack = join(scratch, "production.pck");
  const exporter = spawn(godot, ["--headless", "--path", godotRoot, "--export-pack", "Windows", pack]);
  let exportError = "";
  exporter.stderr.setEncoding("utf8");
  exporter.stderr.on("data", (chunk) => { exportError += chunk; });
  const [code] = await once(exporter, "close");
  assert.equal(code, 0, exportError);
  assert.doesNotMatch(exportError, /ERROR:/);
  const archive = await readFile(pack);
  assert.ok(archive.includes(Buffer.from("vault.gdc")));
  assert.ok(!archive.includes(Buffer.from("addons/game_runtime")));
  console.log("Godot production pack excludes addon files");
  passed = true;
} finally {
  await browser?.close();
  if (child && child.exitCode === null && child.signalCode === null) {
    const done = once(child, "exit");
    child.kill();
    await done;
  }
  await client?.close();
  await vite?.close();
  if (process.env.KEEP_E2E_ARTIFACTS === "1" || !passed) {
    console.log(`Evidence retained in ${scratch}`);
  } else {
    await rm(scratch, { recursive: true, force: true });
  }
}

async function call(name, args) {
  const response = await client.callTool({ name, arguments: args }, undefined, { timeout: 35000 });
  assert.notEqual(response.isError, true, JSON.stringify(response));
  assert.ok(response.structuredContent, JSON.stringify(response));
  return { data: response.structuredContent, content: response.content };
}

async function finish(job) {
  const deadline = Date.now() + 30000;
  while (job.state === "running") {
    assert.ok(Date.now() < deadline, `Job timed out: ${job.job_id}`);
    await delay(150);
    job = (await call("game_get_job", { job_id: job.job_id })).data;
  }
  return job;
}

function allowedEnvironment(names) {
  return Object.fromEntries(names.flatMap((name) => process.env[name] === undefined ? [] : [[name, process.env[name]]]));
}
