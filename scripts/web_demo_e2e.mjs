#!/usr/bin/env node
// 网页演示的真浏览器冒烟：无头 Chrome + CDP，截图 + 收集 console/异常。
//
// 用法：
//   node scripts/web_demo_e2e.mjs <url> <out-dir> [steps.json]
// steps 是一个数组，元素形如：
//   {"shot":"01-gallery"}                     截图
//   {"click":[x,y]}                           在画布上点击（CSS 像素）
//   {"wheel":[x,y,850]}                       滚轮滚动（CSS 像素，正数向下）
//   {"wait":1500}                             等待毫秒
//   {"key":"Escape"}                          发送按键（可用 code/modifiers）
//   {"resize":[1100,700]}                     调整视口，模拟官网拖拽 iframe 尺寸
//   {"eval":"document.title"}                 求值并打印
//   {"expectLayout":"top"}                    读取 __fullfoldLayoutProbe 断言首屏 4 列齐平
//   {"expectLayout":"scroll800"}              断言滚过 800px 后跨桶卡片仍完整可见
//   {"reload":"<url>"}                        重新导航
//
// 退出码：console 里出现 error / JS 异常 / wasm panic 时非 0。

import { spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const CHROME =
  process.env.CHROME_PATH ||
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const PORT = Number(process.env.CDP_PORT || 9333);

const url = process.argv[2];
const outDir = process.argv[3];
const stepsArg = process.argv[4];
if (!url || !outDir) {
  console.error("用法：node scripts/web_demo_e2e.mjs <url> <out-dir> [steps.json]");
  process.exit(2);
}
mkdirSync(outDir, { recursive: true });
const steps = stepsArg
  ? JSON.parse(await import("node:fs").then((fs) => fs.readFileSync(stepsArg, "utf8")))
  : [{ wait: 3500 }, { shot: "01-default" }];

const profile = mkdtempSync(path.join(tmpdir(), "fullfold-web-e2e-"));
const chrome = spawn(
  CHROME,
  [
    "--headless=new",
    `--remote-debugging-port=${PORT}`,
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-extensions",
    "--hide-scrollbars",
    "--force-device-scale-factor=1",
    "--window-size=1400,900",
    // 无 GPU 环境下的软件渲染（WebGL2 回退），避免 wgpu 初始化失败。
    "--enable-unsafe-swiftshader",
    "--use-angle=swiftshader",
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] }
);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitForDevtools() {
  for (let i = 0; i < 100; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/version`);
      if (res.ok) return await res.json();
    } catch {}
    await sleep(150);
  }
  throw new Error("Chrome DevTools 端口没有就绪");
}

let nextId = 1;
const pending = new Map();
const consoleErrors = [];
const pageErrors = [];
const failedRequests = [];
const requestUrls = new Map();
const layoutErrors = [];
const benign = [/Wasm assets loading, will be available soon/];

async function readLayoutProbe(ws) {
  const result = await send(ws, "Runtime.evaluate", {
    expression: "window.__fullfoldLayoutProbe || ''",
    returnByValue: true,
  });
  const raw = result.result?.value;
  if (!raw) return null;
  try {
    return JSON.parse(raw);
  } catch {
    return null;
  }
}

function checkLayout(kind, probe) {
  const errors = [];
  if (!probe) return [`[${kind}] 页面没有 __fullfoldLayoutProbe`];
  if (probe.space !== "gallery") errors.push(`[${kind}] space=${probe.space}`);
  if (probe.mode !== "waterfall") errors.push(`[${kind}] mode=${probe.mode}`);
  if (kind === "top") {
    if (Math.abs(probe.scroll_y) > 0.5) {
      errors.push(`[${kind}] scroll_y=${probe.scroll_y}，首屏必须严格停在 0`);
    }
    if (probe.cols !== 4) errors.push(`[${kind}] cols=${probe.cols}，首屏应为 4 列`);
    if (!(probe.top_safe_h >= 52)) {
      errors.push(`[${kind}] top_safe_h=${probe.top_safe_h}，小于顶栏高度`);
    }
    const tops = (probe.column_tops || []).filter((v) => typeof v === "number");
    if (tops.length !== probe.cols) {
      errors.push(`[${kind}] column_tops=${JSON.stringify(probe.column_tops)}`);
    } else {
      const min = Math.min(...tops);
      const max = Math.max(...tops);
      if (max - min > 0.5) {
        errors.push(`[${kind}] 4 列顶部不齐平：${JSON.stringify(tops)}`);
      }
      if (min < probe.top_safe_h - 0.5) {
        errors.push(
          `[${kind}] 首行顶进顶栏：min=${min} < safe=${probe.top_safe_h}`
        );
      }
    }
    if (Math.abs(probe.top_gap - probe.top_safe_h) > 1.5) {
      errors.push(
        `[${kind}] 首屏顶部留白=${probe.top_gap}，期望≈${probe.top_safe_h}`
      );
    }
  } else if (kind === "scroll800") {
    if (probe.scroll_y < 820) {
      errors.push(`[${kind}] scroll_y=${probe.scroll_y}，未滚过 800px`);
    }
    if (probe.first_visible_band !== 1) {
      errors.push(`[${kind}] first_visible_band=${probe.first_visible_band}`);
    }
    const crossing = probe.crossing || [];
    if (crossing.length === 0) {
      errors.push(`[${kind}] 800px 边界没有跨桶卡片`);
    }
    for (const card of crossing) {
      if (!card.visible) {
        errors.push(`[${kind}] 跨桶卡片 ${card.ix} 消失`);
      }
      if (card.owner !== probe.first_visible_band) {
        errors.push(
          `[${kind}] 跨桶卡片 ${card.ix} owner=${card.owner}，应为 ${probe.first_visible_band}`
        );
      }
      if (typeof card.render_top !== "number" || card.render_top >= 0) {
        errors.push(
          `[${kind}] 跨桶卡片 ${card.ix} render_top=${card.render_top}，应为负值`
        );
      }
    }
    if (probe.top_gap > 24) {
      errors.push(`[${kind}] 滚动后顶部空白=${probe.top_gap}px，出现大片缺口`);
    }
    if (probe.visible_cards < 4) {
      errors.push(`[${kind}] 可见卡片仅 ${probe.visible_cards} 张`);
    }
  }
  return errors;
}

function send(ws, method, params = {}) {
  const id = nextId++;
  ws.send(JSON.stringify({ id, method, params }));
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
}

async function main() {
  await waitForDevtools();
  const target = await fetch(
    `http://127.0.0.1:${PORT}/json/new?about:blank`,
    { method: "PUT" }
  ).then((r) => r.json());
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = reject;
  });

  ws.onmessage = (event) => {
    const message = JSON.parse(event.data);
    if (message.id && pending.has(message.id)) {
      const { resolve, reject } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) reject(new Error(JSON.stringify(message.error)));
      else resolve(message.result);
      return;
    }
    if (message.method === "Runtime.consoleAPICalled") {
      const { type, args } = message.params;
      const text = args
        .map((a) => (a.value !== undefined ? a.value : a.description || a.type))
        .join(" ");
      if (type === "error") {
        if (benign.some((re) => re.test(text))) {
          // gpui-kit 的 wasm 图标加载器用 error 日志驱动重试，不算失败。
          console.log(`[console.retry] ${text}`);
        } else {
          consoleErrors.push(text);
        }
      } else {
        console.log(`[console.${type}] ${text}`);
      }
    } else if (message.method === "Runtime.exceptionThrown") {
      pageErrors.push(
        message.params.exceptionDetails?.exception?.description ||
          message.params.exceptionDetails?.text ||
          "unknown exception"
      );
    } else if (message.method === "Network.requestWillBeSent") {
      requestUrls.set(message.params.requestId, message.params.request.url);
    } else if (message.method === "Network.responseReceived") {
      const { response, requestId } = message.params;
      if (response.status >= 400) {
        failedRequests.push({
          url: response.url || requestUrls.get(requestId) || "?",
          status: response.status,
        });
      }
    } else if (message.method === "Network.loadingFailed") {
      const { requestId, errorText, canceled } = message.params;
      if (!canceled) {
        failedRequests.push({
          url: requestUrls.get(requestId) || "?",
          error: errorText,
        });
      }
    }
  };

  await send(ws, "Page.enable");
  await send(ws, "Runtime.enable");
  await send(ws, "Network.enable");
  await send(ws, "Page.navigate", { url });
  await sleep(500);

  for (const step of steps) {
    if (step.wait) await sleep(step.wait);
    if (step.reload) {
      await send(ws, "Page.navigate", { url: step.reload });
      await sleep(500);
    }
    if (step.click) {
      const [x, y] = step.click;
      const button = step.button || "left";
      await send(ws, "Input.dispatchMouseEvent", {
        type: "mouseMoved",
        x,
        y,
        button: "none",
      });
      await send(ws, "Input.dispatchMouseEvent", {
        type: "mousePressed",
        x,
        y,
        button,
        clickCount: 1,
      });
      await sleep(60);
      await send(ws, "Input.dispatchMouseEvent", {
        type: "mouseReleased",
        x,
        y,
        button,
        clickCount: 1,
      });
      await sleep(step.after || 400);
    }
    if (step.wheel) {
      const [x, y, deltaY] = step.wheel;
      await send(ws, "Input.dispatchMouseEvent", {
        type: "mouseWheel",
        x,
        y,
        deltaX: 0,
        deltaY,
      });
      await sleep(step.after || 700);
    }
    if (step.resize) {
      const [width, height] = step.resize;
      await send(ws, "Emulation.setDeviceMetricsOverride", {
        width,
        height,
        deviceScaleFactor: 1,
        mobile: false,
      });
      await sleep(step.after || 700);
    }
    if (step.key) {
      const keyCode =
        {
          Escape: 27,
          Enter: 13,
          Space: 32,
          " ": 32,
          ArrowUp: 38,
          ArrowDown: 40,
          Home: 36,
          End: 35,
          ",": 188,
        }[step.key] ?? 0;
      const params = {
        key: step.key,
        code: step.code || step.key,
        windowsVirtualKeyCode: keyCode,
        modifiers: step.modifiers || 0,
      };
      await send(ws, "Input.dispatchKeyEvent", { type: "keyDown", ...params });
      await send(ws, "Input.dispatchKeyEvent", { type: "keyUp", ...params });
      await sleep(step.after || 300);
    }
    if (step.eval) {
      const result = await send(ws, "Runtime.evaluate", {
        expression: step.eval,
        returnByValue: true,
      });
      console.log(`[eval] ${step.eval} =>`, JSON.stringify(result.result?.value));
    }
    if (step.expectLayout) {
      const probe = await readLayoutProbe(ws);
      const errors = checkLayout(step.expectLayout, probe);
      layoutErrors.push(...errors);
      console.log(
        `[layout:${step.expectLayout}] ${errors.length ? "FAIL" : "OK"} ` +
          `scroll_y=${probe?.scroll_y} cols=${probe?.cols} ` +
          `first=${probe?.first_visible_band} top_gap=${probe?.top_gap} ` +
          `crossing=${probe?.crossing?.length ?? 0}`
      );
      for (const error of errors) console.error("[layout.error]", error);
      await sleep(step.after || 200);
    }
    if (step.shot) {
      const shot = await send(ws, "Page.captureScreenshot", {
        format: "png",
        captureBeyondViewport: false,
      });
      const file = path.join(outDir, `${step.shot}.png`);
      writeFileSync(file, Buffer.from(shot.data, "base64"));
      console.log(`[shot] ${file}`);
    }
  }

  writeFileSync(
    path.join(outDir, "console.json"),
    JSON.stringify({ consoleErrors, pageErrors, failedRequests, layoutErrors }, null, 2)
  );
  console.log(
    `[result] console errors=${consoleErrors.length} page errors=${pageErrors.length} ` +
      `failed requests=${failedRequests.length} layout errors=${layoutErrors.length}`
  );
  for (const error of consoleErrors) console.error("[console.error]", error);
  for (const error of pageErrors) console.error("[pageerror]", error);
  for (const request of failedRequests) console.error("[request]", JSON.stringify(request));
  for (const error of layoutErrors) console.error("[layout.error]", error);

  ws.close();
  chrome.kill("SIGKILL");
  await sleep(300);
  try {
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {}
  if (
    consoleErrors.length ||
    pageErrors.length ||
    failedRequests.length ||
    layoutErrors.length
  ) {
    process.exitCode = 1;
  }
}

main().catch((error) => {
  console.error(error);
  chrome.kill("SIGKILL");
  try {
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {}
  process.exitCode = 1;
});
