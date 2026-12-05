// Copy with the adapter for a self-contained game development test.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { chromium } from 'playwright';
import { createServer } from 'vite';

async function waitForState(readState, matches, description) {
  const deadline = performance.now() + 5_000;
  while (performance.now() < deadline) {
    const state = await readState();
    if (matches(state)) {
      return state;
    }
    await delay(50);
  }
  throw new Error(`Runtime did not report ${description}`);
}

async function measureImage(page, data) {
  return page.evaluate(async encoded => {
    const image = new Image();
    image.src = `data:image/png;base64,${encoded}`;
    await image.decode();
    const thumbnail = document.createElement('canvas');
    thumbnail.width = thumbnail.height = 32;
    const context = thumbnail.getContext('2d');
    context.drawImage(image, 0, 0, 32, 32);
    const pixels = context.getImageData(0, 0, 32, 32).data;
    const colors = new Set();
    for (let i = 0; i < pixels.length; i += 4) {
      colors.add(`${pixels[i]},${pixels[i + 1]},${pixels[i + 2]}`);
    }
    return { width: image.width, height: image.height, colors: colors.size };
  }, data);
}

export async function smokeBrowserRuntime({ project, engine, port, browserArgs = [], play, expectedMetrics }) {
  const origin = `http://127.0.0.1:${port}`;
  const output = process.env.GAME_RUNTIME_SMOKE_OUTPUT ?? 'test-results/runtime-smoke';
  const vite = await createServer({
    server: { host: '127.0.0.1', port, strictPort: true, hmr: false },
  });
  let browser;
  let mcp;
  let closed;
  try {
    await vite.listen();
    mcp = spawn('python3', ['tools/game-runtime/start.py'], {
      stdio: ['pipe', 'pipe', 'inherit'],
      signal: AbortSignal.timeout(60_000),
    });
    let processError;
    mcp.on('error', error => { processError = error; });
    mcp.stdin.on('error', error => { processError = error; });
    closed = new Promise(resolve => mcp.once('close', resolve));
    const lines = createInterface({ input: mcp.stdout })[Symbol.asyncIterator]();
    let nextId = 0;
    function send(method, params, id) {
      mcp.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    }
    async function request(method, params) {
      const id = ++nextId;
      send(method, params, id);
      while (true) {
        const line = await lines.next();
        if (line.done) {
          throw new Error(`MCP exited before answering ${method}`, { cause: processError });
        }
        const response = JSON.parse(line.value);
        if (response.id === id) {
          assert.ok(!response.error, `${method} returned an MCP error`);
          return response.result;
        }
      }
    }
    async function call(name, args) {
      const result = await request('tools/call', { name, arguments: args });
      assert.ok(!result.isError, `${name} returned a tool error`);
      return result;
    }
    async function data(name, args) {
      const result = await call(name, args);
      return result.structuredContent;
    }

    await request('initialize', {
      protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'game-runtime-smoke', version: '1' },
    });
    send('notifications/initialized', {});
    browser = await chromium.launch({ args: browserArgs });
    const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
    page.setDefaultTimeout(10_000);
    const pageErrors = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await page.goto(`${origin}/?runtime`);
    const panel = page.getByText('Local runtime tools', { exact: true });
    await panel.click();
    const { code, bridge_url: bridgeURL } = await data('game_create_browser_pairing', { project_id: project, origin });
    await page.getByLabel('Local development bridge').fill(bridgeURL);
    // Set the ephemeral secret without exposing its value in Playwright action logs.
    await page.getByLabel('One-time pairing code').evaluate((input, value) => { input.value = value; }, code);
    await page.getByRole('button', { name: 'Connect', exact: true }).click();
    const status = panel.locator('..').locator('output');
    await status.filter({ hasText: /^connected(?:$| ·)/ }).waitFor();
    await panel.click();

    const { instances } = await data('game_list_instances', { project_id: project });
    assert.equal(instances.length, 1);
    assert.equal(instances[0].engine, engine);
    const target = { runtime_id: instances[0].runtime_id };
    const { capabilities } = await data('game_get_capabilities', target);
    assert.deepEqual(capabilities.toSorted(), ['metrics', 'screenshot', 'state']);
    const readState = () => data('game_get_state', target);
    const before = await readState();
    const after = await play(page, before, (matches, description) => waitForState(readState, matches, description));
    assert.ok(after.frame > before.frame, 'the simulation advanced while playing');

    const metrics = await data('game_get_metrics', target);
    for (const name of expectedMetrics) {
      const sample = metrics.samples[name];
      assert.equal(sample?.source, 'measured', `${name} is measured`);
      assert.ok(Number.isFinite(sample.value) && sample.value > 0, `${name} has a positive value`);
    }
    const capture = await call('game_capture_screenshot', { ...target, max_width: 640, max_height: 360 });
    const png = capture.content.find(item => item.type === 'image');
    assert.equal(png?.mimeType, 'image/png');
    const image = await measureImage(page, png.data);
    assert.equal(image.width, capture.structuredContent.width);
    assert.equal(image.height, capture.structuredContent.height);
    assert.ok(image.width <= 640 && image.height <= 360);
    assert.ok(image.colors > 16, 'the runtime PNG contains varied canvas pixels');
    assert.deepEqual(pageErrors, []);

    await mkdir(output, { recursive: true });
    await writeFile(join(output, 'runtime.png'), Buffer.from(png.data, 'base64'));
    await page.screenshot({ path: join(output, 'full-page.png') });
    await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide', { persisted: true })));
    assert.match(await status.textContent(), /^Disconnected\b/, 'a restored page does not show a closed runtime as connected');
    const summary = { project, engine, browser: browser.version(), before, after, metrics, image };
    await writeFile(join(output, 'summary.json'), JSON.stringify(summary, null, 2));
    console.log(`${project}: ${engine} pairing, input, state, metrics and PNG passed (${output})`);
  } finally {
    mcp?.kill();
    await Promise.all([closed, browser?.close(), vite.close()]);
  }
}
