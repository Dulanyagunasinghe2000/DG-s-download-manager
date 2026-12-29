/* DG Download Manager - Popup Controller */

let port = 49675;

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let i = 0;
  let val = bytes;
  while (val >= 1024 && i < units.length - 1) {
    val /= 1024;
    i++;
  }
  return `${val < 10 && i > 0 ? val.toFixed(1) : Math.round(val)} ${units[i]}`;
}

function baseUrl() {
  return `http://127.0.0.1:${port}`;
}

async function init() {
  const cfg = await chrome.storage.local.get({
    port: 49675,
    autoCapture: true,
    autoLaunchApp: true,
    videoGrabber: true,
    showVideoPill: true,
    minSizeKb: 256
  });
  port = cfg.port || 49675;
  document.getElementById("portInput").value = port;
  document.getElementById("minKbInput").value = cfg.minSizeKb;
  document.getElementById("autoCapture").checked = Boolean(cfg.autoCapture);
  document.getElementById("autoLaunchApp").checked = Boolean(cfg.autoLaunchApp);
  document.getElementById("videoGrabber").checked = Boolean(cfg.videoGrabber);
  document.getElementById("showVideoPill").checked = Boolean(cfg.showVideoPill);

  for (const id of ["autoCapture", "autoLaunchApp", "videoGrabber", "showVideoPill"]) {
    document.getElementById(id).addEventListener("change", (e) => {
      chrome.storage.local.set({ [id]: e.target.checked });
    });
  }

  document.getElementById("saveCfgBtn").addEventListener("click", () => {
    const newPort = parseInt(document.getElementById("portInput").value, 10) || 49675;
    const minSizeKb = parseInt(document.getElementById("minKbInput").value, 10) || 0;
    port = newPort;
    chrome.storage.local.set({ port: newPort, minSizeKb });
    refreshBridge();
  });

  document.getElementById("addBtn").addEventListener("click", async () => {
    const input = document.getElementById("urlInput");
    const url = input.value.trim();
    if (!url) return;
    await chrome.runtime.sendMessage({ action: "sendToDgdm", url });
    input.value = "";
    setTimeout(refreshBridge, 350);
  });

  document.getElementById("grabPageBtn").addEventListener("click", async () => {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab || !tab.url) return;
    await chrome.runtime.sendMessage({
      action: "sendToDgdm",
      url: tab.url,
      ytdlp: true
    });
  });

  document.getElementById("pauseAllBtn").addEventListener("click", async () => {
    await fetch(`${baseUrl()}/api/control`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ action: "pause_all" })
    }).catch(() => {});
    refreshBridge();
  });

  document.getElementById("clearMediaBtn").addEventListener("click", async () => {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab) {
      await chrome.runtime.sendMessage({ action: "clearTabMedia", tabId: tab.id }).catch(() => {});
    }
    await fetch(`${baseUrl()}/api/media`, { method: "DELETE" }).catch(() => {});
    loadTabMedia();
  });

  loadTabMedia();
  refreshBridge();
  setInterval(refreshBridge, 1200);
}

async function loadTabMedia() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab) return;
  chrome.runtime.sendMessage({ action: "getTabMedia", tabId: tab.id }, (resp) => {
    const items = (resp && resp.items) || [];
    const list = document.getElementById("mediaList");
    document.getElementById("mediaCount").textContent = String(items.length);
    if (!items.length) {
      list.className = "list empty";
      list.textContent = "No media streams detected yet on this tab.";
      return;
    }
    list.className = "list";
    list.innerHTML = "";
    items.forEach((m) => {
      const card = document.createElement("div");
      card.className = "card";
      const filePart = (m.url.split("?")[0].split("/").pop() || "stream").slice(0, 42);
      card.innerHTML = `
        <div class="card-row">
          <span class="card-name" title="${m.url}">${filePart}</span>
          <div style="display:flex;gap:4px">
            <button class="btn tiny primary dl-btn">Download</button>
            <button class="btn tiny rm-btn" title="Remove from detected list">×</button>
          </div>
        </div>
        <div class="card-meta">${m.media_type.toUpperCase()} • ${m.size ? formatBytes(m.size) : "Stream"}</div>
      `;
      card.querySelector(".dl-btn").addEventListener("click", () => {
        chrome.runtime.sendMessage({
          action: "sendToDgdm",
          url: m.url,
          referer: tab.url || ""
        });
      });
      card.querySelector(".rm-btn").addEventListener("click", async () => {
        await chrome.runtime.sendMessage({
          action: "deleteTabMedia",
          tabId: tab.id,
          url: m.url
        }).catch(() => {});
        loadTabMedia();
      });
      list.appendChild(card);
    });
  });
}

async function refreshBridge() {
  const dot = document.getElementById("statusDot");
  const statusText = document.getElementById("statusText");
  const speedEl = document.getElementById("globalSpeed");
  const dlList = document.getElementById("dlList");

  try {
    const pingRes = await fetch(`${baseUrl()}/api/ping`);
    if (!pingRes.ok) throw new Error("Offline");
    const ping = await pingRes.json();
    dot.className = "dot online";
    statusText.textContent = `Connected • ${ping.active_count} active`;
    speedEl.textContent = `↓ ${formatBytes(ping.download_speed)}/s`;

    const dlRes = await fetch(`${baseUrl()}/api/downloads`);
    const dlData = await dlRes.json();
    const items = (dlData.items || []).slice(0, 8);
    if (!items.length) {
      dlList.className = "list empty";
      dlList.textContent = "No downloads yet.";
      return;
    }
    dlList.className = "list";
    dlList.innerHTML = "";
    items.forEach((item) => {
      const card = document.createElement("div");
      card.className = "card";
      const isPaused = item.status === "paused" || item.status === "error";
      const isDone = item.status === "completed";
      const btnHtml = isDone
        ? `<span style="color:#22c55e;font-weight:700">Done</span>`
        : `<button class="btn tiny">${isPaused ? "▶" : "⏸"}</button>`;
      card.innerHTML = `
        <div class="card-row">
          <span class="card-name" title="${item.filename}">${item.filename}</span>
          ${btnHtml}
        </div>
        <div class="card-meta">${item.status} • ${item.progress.toFixed(1)}% • ${item.speed > 0 ? formatBytes(item.speed) + "/s" : formatBytes(item.total_size)}</div>
        <div class="progress-track"><div class="progress-fill ${isDone ? "done" : ""}" style="width:${item.progress}%"></div></div>
      `;
      const btn = card.querySelector("button");
      if (btn) {
        btn.addEventListener("click", async () => {
          await fetch(`${baseUrl()}/api/control`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ action: isPaused ? "resume" : "pause", id: item.id })
          });
          refreshBridge();
        });
      }
      dlList.appendChild(card);
    });
  } catch {
    dot.className = "dot offline";
    chrome.runtime.sendMessage({ action: "getStatus" }, (st) => {
      if (st && st.lastNativeError) {
        statusText.textContent = `Offline (${st.lastNativeError.slice(0, 38)})`;
      } else {
        statusText.textContent = "App Offline (auto-launches on download)";
      }
    });
    speedEl.textContent = "↓ 0 B/s";
  }
}

init();
