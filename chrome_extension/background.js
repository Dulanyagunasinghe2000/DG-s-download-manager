/* DG Download Manager - Manifest V3 Background Service Worker */

const NATIVE_HOST_NAME = "com.dgdm.host";

const DEFAULT_CFG = {
  port: 49675,
  autoCapture: true,
  autoLaunchApp: true,
  videoGrabber: true,
  showVideoPill: true,
  minSizeKb: 256,
  ignoredExtensions: ["html", "htm", "css", "js", "json", "xml", "svg", "webp", "png", "jpg", "jpeg", "gif"],
  ignoredDomains: []
};

let cfg = { ...DEFAULT_CFG };
let altBypassUntil = 0;
let launchPromise = null;
let lastNativeError = "";
const bypassUrls = new Set();
const tabMedia = new Map(); // tabId -> Map<url, mediaObj>

async function loadConfig() {
  const stored = await chrome.storage.local.get(DEFAULT_CFG);
  cfg = { ...DEFAULT_CFG, ...stored };
}
loadConfig();

chrome.storage.onChanged.addListener((changes) => {
  for (const [k, v] of Object.entries(changes)) {
    if (k in DEFAULT_CFG) cfg[k] = v.newValue;
  }
});

function baseUrl() {
  return `http://127.0.0.1:${cfg.port || 49675}`;
}

const VIDEO_PLATFORM_DOMAINS = [
  "youtube.com",
  "youtu.be",
  "youtube-nocookie.com",
  "tiktok.com",
  "instagram.com",
  "facebook.com",
  "fb.watch",
  "x.com",
  "twitter.com",
  "fxtwitter.com",
  "vxtwitter.com",
  "reddit.com",
  "v.redd.it",
  "twitch.tv",
  "vimeo.com",
  "dailymotion.com",
  "dai.ly",
  "bilibili.com",
  "b23.tv",
  "rumble.com",
  "kick.com",
  "threads.net",
  "threads.com",
  "pinterest.com",
  "pin.it",
  "streamable.com",
  "loom.com",
  "wistia.com",
  "wistia.net",
  "soundcloud.com",
  "bandcamp.com",
  "mixcloud.com",
  "odysee.com",
  "bitchute.com",
  "vk.com",
  "vkvideo.ru",
  "ok.ru",
  "rutube.ru",
  "coub.com",
  "ted.com",
  "nicovideo.jp",
  "nico.ms",
  "imgur.com",
  "9gag.com",
  "tumblr.com",
  "linkedin.com",
  "snapchat.com",
  "bsky.app"
];

const DIRECT_FILE_EXT_RE = /\.(mp4|mkv|webm|avi|mov|flv|wmv|m4v|ts|mp3|flac|wav|aac|ogg|opus|m4a|zip|rar|7z|tar|gz|iso|exe|msi|apk|pdf|m3u8|mpd|torrent|png|jpg|jpeg|webp|gif|svg)$/i;

function isVideoPlatformUrl(url) {
  try {
    const u = new URL(url);
    if (u.protocol !== "http:" && u.protocol !== "https:") return false;
    const host = u.hostname.toLowerCase();
    const match = VIDEO_PLATFORM_DOMAINS.some((d) => host === d || host.endsWith("." + d));
    if (!match) return false;
    const path = u.pathname.replace(/\/+$/, "");
    if (DIRECT_FILE_EXT_RE.test(path)) return false;
    return true;
  } catch {
    return false;
  }
}

async function isBridgeAlive() {
  try {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 250);
    const res = await fetch(`${baseUrl()}/api/ping`, { signal: controller.signal });
    clearTimeout(timer);
    return res.ok;
  } catch {
    return false;
  }
}

async function ensureAppRunning(forceLaunch = false) {
  if (await isBridgeAlive()) {
    lastNativeError = "";
    return true;
  }
  if (!cfg.autoLaunchApp && !forceLaunch) return false;

  if (launchPromise) return launchPromise;

  launchPromise = (async () => {
    try {
      const resp = await chrome.runtime.sendNativeMessage(NATIVE_HOST_NAME, {
        action: "launch",
        port: Number(cfg.port || 49675)
      });
      if (resp && resp.ok) {
        lastNativeError = "";
        return true;
      }
      lastNativeError = (resp && resp.error) || "Native host did not start app";
      return false;
    } catch (err) {
      lastNativeError = String(err && err.message ? err.message : err);
      return false;
    } finally {
      launchPromise = null;
    }
  })();

  return launchPromise;
}

async function getCookieHeader(url) {
  try {
    if (!url || !url.startsWith("http")) return "";
    const cookies = await chrome.cookies.getAll({ url });
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

function getExtFromUrl(url, filename = "") {
  const target = (filename || url.split("?")[0]).toLowerCase();
  const dot = target.lastIndexOf(".");
  if (dot === -1) return "";
  return target.slice(dot + 1).replace(/[^a-z0-9]/g, "");
}

function shouldInterceptDownload(item) {
  if (!cfg.autoCapture) return false;
  if (Date.now() < altBypassUntil) return false;
  const url = item.finalUrl || item.url || "";
  if (bypassUrls.has(url)) {
    bypassUrls.delete(url);
    return false;
  }
  if (!url.startsWith("http://") && !url.startsWith("https://")) return false;
  if (url.startsWith("http://127.0.0.1:") || url.startsWith("http://localhost:")) return false;

  try {
    const host = new URL(url).hostname.toLowerCase();
    if ((cfg.ignoredDomains || []).some((d) => d && host.includes(d.toLowerCase()))) {
      return false;
    }
  } catch {
    return false;
  }

  const ext = getExtFromUrl(url, item.filename || "");
  if (ext && (cfg.ignoredExtensions || []).includes(ext)) {
    return false;
  }

  const alwaysCaptureExts = new Set([
    "zip", "rar", "7z", "tar", "gz", "iso", "exe", "msi", "msix", "apk",
    "mp4", "mkv", "webm", "avi", "mov", "mp3", "flac", "pdf", "torrent"
  ]);
  if (alwaysCaptureExts.has(ext)) return true;

  const minBytes = Math.max(0, Number(cfg.minSizeKb || 0)) * 1024;
  if (item.fileSize > 0 && item.fileSize < minBytes) {
    return false;
  }
  return true;
}

async function handoffDownload(dlItem) {
  const url = dlItem.finalUrl || dlItem.url;

  const [cookies, alive] = await Promise.all([
    getCookieHeader(url),
    ensureAppRunning(false)
  ]);
  if (!alive) {
    // Fall back to browser download only if DGDM cannot be started
    bypassUrls.add(url);
    setTimeout(() => bypassUrls.delete(url), 10000);
    chrome.downloads.download({ url }).catch(() => {});
    return;
  }

  await fetch(`${baseUrl()}/api/download`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      url,
      filename: dlItem.filename ? dlItem.filename.split(/[\\/]/).pop() : "",
      referer: dlItem.referrer || "",
      cookies,
      user_agent: navigator.userAgent,
      fileSize: dlItem.fileSize > 0 ? dlItem.fileSize : 0
    })
  }).catch(() => {});
}

// Intercept browser downloads immediately (zero await before cancel)
chrome.downloads.onCreated.addListener((dlItem) => {
  if (!shouldInterceptDownload(dlItem)) return;
  chrome.downloads.cancel(dlItem.id).then(
    () => chrome.downloads.erase({ id: dlItem.id }).catch(() => {}),
    () => {}
  );
  handoffDownload(dlItem);
});

chrome.downloads.onDeterminingFilename.addListener((dlItem) => {
  if (!shouldInterceptDownload(dlItem)) return;
  chrome.downloads.cancel(dlItem.id).then(
    () => chrome.downloads.erase({ id: dlItem.id }).catch(() => {}),
    () => {}
  );
});

// Sniff live video / audio / HLS / DASH streams
function detectStreamKind(url, mime) {
  const lowerUrl = (url || "").split("?")[0].toLowerCase();
  const lowerMime = (mime || "").toLowerCase();
  if (lowerUrl.endsWith(".m3u8") || lowerMime.includes("mpegurl")) return "hls";
  if (lowerUrl.endsWith(".mpd") || lowerMime.includes("dash+xml")) return "dash";
  if (lowerMime.startsWith("video/") || /\.(mp4|webm|mkv|flv|mov|m4v)$/.test(lowerUrl)) return "video";
  if (lowerMime.startsWith("audio/") || /\.(mp3|m4a|aac|ogg|opus|flac)$/.test(lowerUrl)) return "audio";
  return "";
}

function updateBadge(tabId) {
  if (tabId < 0) return;
  const map = tabMedia.get(tabId);
  const count = map ? map.size : 0;
  chrome.action.setBadgeText({ tabId, text: count > 0 ? String(count) : "" }).catch(() => {});
  chrome.action.setBadgeBackgroundColor({ tabId, color: "#0284C7" }).catch(() => {});
}

chrome.webRequest.onHeadersReceived.addListener(
  (details) => {
    if (details.tabId < 0) return;
    if (details.url.startsWith("http://127.0.0.1:")) return;
    if (details.statusCode >= 400) return;

    let mime = "";
    let size = 0;
    let disp = "";
    for (const h of details.responseHeaders || []) {
      const name = h.name.toLowerCase();
      if (name === "content-type") mime = h.value || "";
      else if (name === "content-length") size = parseInt(h.value || "0", 10) || 0;
      else if (name === "content-disposition") disp = h.value || "";
    }

    // Pre-warm DGDM launch immediately when a file attachment download response arrives
    if (
      cfg.autoCapture &&
      cfg.autoLaunchApp &&
      (details.type === "main_frame" || details.type === "sub_frame") &&
      (disp.toLowerCase().includes("attachment") ||
        /application\/(x-msdownload|x-msi|octet-stream|zip|x-rar|x-7z|x-bittorrent|pdf)/i.test(mime))
    ) {
      ensureAppRunning(false);
    }

    if (!cfg.videoGrabber) return;

    const kind = detectStreamKind(details.url, mime);
    if (!kind) return;
    if ((kind === "video" || kind === "audio") && size > 0 && size < 80 * 1024) return;
    if (/seg-\d+|\.ts(\?|$)/i.test(details.url) && kind !== "hls") return;

    let map = tabMedia.get(details.tabId);
    if (!map) {
      map = new Map();
      tabMedia.set(details.tabId, map);
    }
    if (map.has(details.url)) return;

    const entry = {
      url: details.url,
      media_type: kind,
      mime_type: mime,
      size,
      detected_at: Date.now()
    };
    map.set(details.url, entry);
    if (map.size > 30) {
      const firstKey = map.keys().next().value;
      map.delete(firstKey);
    }
    updateBadge(details.tabId);

    // Forward to DGDM if already running
    chrome.tabs.get(details.tabId, async (tab) => {
      if (chrome.runtime.lastError || !tab) return;
      if (!(await isBridgeAlive())) return;
      const cookies = await getCookieHeader(details.url);
      fetch(`${baseUrl()}/api/media`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          url: details.url,
          page_url: tab.url || "",
          page_title: tab.title || "",
          media_type: kind,
          mime_type: mime,
          size,
          cookies
        })
      }).catch(() => {});
    });
  },
  { urls: ["http://*/*", "https://*/*"] },
  ["responseHeaders"]
);

chrome.tabs.onRemoved.addListener((tabId) => {
  tabMedia.delete(tabId);
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  if (changeInfo.status === "loading" && changeInfo.url) {
    tabMedia.delete(tabId);
    updateBadge(tabId);
  }
});

// Context Menus
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "dgdm-download-link",
      title: "Download with DG Download Manager",
      contexts: ["link", "video", "audio", "image"]
    });
    chrome.contextMenus.create({
      id: "dgdm-grab-page-video",
      title: "Grab Video from This Page (DGDM)",
      contexts: ["page", "video"]
    });
    chrome.contextMenus.create({
      id: "dgdm-download-all",
      title: "Download ALL Links on Page (DGDM Batch)",
      contexts: ["page"]
    });
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === "dgdm-download-link") {
    const targetUrl = info.linkUrl || info.srcUrl;
    if (!targetUrl) return;
    const [ok, cookies] = await Promise.all([
      ensureAppRunning(true),
      getCookieHeader(targetUrl)
    ]);
    if (!ok) return;
    fetch(`${baseUrl()}/api/download`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        url: targetUrl,
        referer: info.pageUrl || (tab && tab.url) || "",
        cookies,
        user_agent: navigator.userAgent,
        ytdlp: isVideoPlatformUrl(targetUrl)
      })
    }).catch(() => {});
  } else if (info.menuItemId === "dgdm-grab-page-video") {
    const pageUrl = (tab && tab.url) || info.pageUrl;
    if (!pageUrl) return;
    const [ok, cookies] = await Promise.all([
      ensureAppRunning(true),
      getCookieHeader(pageUrl)
    ]);
    if (!ok) return;
    fetch(`${baseUrl()}/api/download`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        url: pageUrl,
        ytdlp: true,
        referer: pageUrl,
        cookies,
        user_agent: navigator.userAgent
      })
    }).catch(() => {});
  } else if (info.menuItemId === "dgdm-download-all" && tab && tab.id) {
    chrome.tabs.sendMessage(tab.id, { action: "collectPageLinks" }, async (resp) => {
      if (chrome.runtime.lastError || !resp || !resp.links) return;
      if (!(await ensureAppRunning(true))) return;
      fetch(`${baseUrl()}/api/batch`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          links: resp.links,
          referer: tab.url || "",
          cookies: await getCookieHeader(tab.url || "")
        })
      }).catch(() => {});
    });
  }
});

// Messages from content script & popup
chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (msg.action === "altKeyState") {
    if (msg.pressed) altBypassUntil = Date.now() + 2500;
    else altBypassUntil = 0;
    return false;
  }

  if (msg.action === "getStatus") {
    sendResponse({ extensionId: chrome.runtime.id, lastNativeError });
    return false;
  }

  if (msg.action === "getTabMedia") {
    const tabId = msg.tabId;
    const map = tabMedia.get(tabId);
    sendResponse({ items: map ? Array.from(map.values()) : [] });
    return false;
  }

  if (msg.action === "clearTabMedia") {
    if (msg.tabId !== undefined) {
      tabMedia.delete(msg.tabId);
      updateBadge(msg.tabId);
    }
    sendResponse({ ok: true });
    return false;
  }

  if (msg.action === "deleteTabMedia") {
    const map = tabMedia.get(msg.tabId);
    if (map && msg.url) {
      map.delete(msg.url);
      updateBadge(msg.tabId);
    }
    sendResponse({ ok: true });
    return false;
  }

  if (msg.action === "launchApp") {
    ensureAppRunning(true)
      .then((ok) => sendResponse({ ok, error: lastNativeError }))
      .catch((err) => sendResponse({ ok: false, error: String(err) }));
    return true;
  }

  if (msg.action === "sendToDgdm") {
    (async () => {
      const [ok, cookies] = await Promise.all([
        ensureAppRunning(true),
        getCookieHeader(msg.url)
      ]);
      if (!ok) {
        sendResponse({ ok: false, error: lastNativeError || "Could not start DG Download Manager" });
        return;
      }
      const res = await fetch(`${baseUrl()}/api/download`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          url: msg.url,
          filename: msg.filename || "",
          referer: msg.referer || (sender.tab && sender.tab.url) || "",
          cookies,
          user_agent: navigator.userAgent,
          ytdlp: Boolean(msg.ytdlp || isVideoPlatformUrl(msg.url)),
          silent: Boolean(msg.silent)
        })
      });
      sendResponse({ ok: res.ok });
    })().catch((err) => sendResponse({ ok: false, error: String(err) }));
    return true;
  }

  return false;
});
