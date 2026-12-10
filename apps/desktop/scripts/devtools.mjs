// Evaluates JavaScript in the running dev app over the WebView2 DevTools protocol.
// Start the app with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222, then:
//   node scripts/devtools.mjs "sigmaray.status.text"
// In dev builds the store is exposed as `window.sigmaray`. Promises are awaited.
const port = process.env.SIGMARAY_DEVTOOLS_PORT ?? "9222";
const expression = process.argv.slice(2).join(" ");
if (!expression) {
  console.error("usage: node scripts/devtools.mjs <expression>");
  process.exit(2);
}

const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = targets.find((t) => t.type === "page" && /localhost|tauri/.test(t.url));
if (!page) {
  console.error(`no app page among ${targets.length} DevTools targets`);
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => {
  ws.onopen = resolve;
  ws.onerror = reject;
});
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id !== 1) return;
  const r = msg.result;
  if (r?.exceptionDetails) {
    console.error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    process.exitCode = 1;
  } else {
    const v = r?.result?.value;
    console.log(typeof v === "string" ? v : JSON.stringify(v, null, 2));
  }
  ws.close();
};
ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression: `(async () => (${expression}))()`, awaitPromise: true, returnByValue: true } }));
