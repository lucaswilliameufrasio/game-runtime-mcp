import { GameRuntimeAdapter, type RuntimeOptions } from "@game-runtime/three";

export function install(options: Omit<RuntimeOptions, "url" | "pairingCode">, attach: (adapter: GameRuntimeAdapter) => void): void {
  const panel = document.querySelector("#development");
  if (!panel) {
    return;
  }
  const form = document.createElement("form");
  form.innerHTML = `<label>Local development bridge <input name="bridge" value="ws://127.0.0.1:38041/runtime" required></label>
    <label>One-time pairing code <input name="pairing" type="password" autocomplete="off" required></label>
    <button type="submit">Connect</button><output aria-live="polite">Not connected</output>`;
  const output = form.querySelector("output");
  panel.append(form);
  let adapter: GameRuntimeAdapter | undefined;
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const data = new FormData(form);
    const url = data.get("bridge");
    const pairingCode = data.get("pairing");
    if (typeof url !== "string" || typeof pairingCode !== "string" || !output) {
      return;
    }
    adapter?.dispose();
    try {
      adapter = new GameRuntimeAdapter({
        ...options, url, pairingCode,
        onStatus: (status) => {
          output.textContent = status === "rejected" ? "Pairing rejected. Request a new code."
            : `${status}${status === "connected" && adapter ? ` · ${adapter.runtimeId}` : ""}`;
        },
      });
      attach(adapter);
      form.reset();
    } catch {
      output.textContent = "Invalid local bridge settings.";
    }
  });
  window.addEventListener("pagehide", () => adapter?.dispose());
}
