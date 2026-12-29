/* DG Download Manager - Lightweight Content Script */

(() => {
  let showPill = true;
  let autoCapture = true;
  let altHeld = false;

  chrome.storage.local.get({ showVideoPill: true, autoCapture: true }, (res) => {
    showPill = Boolean(res.showVideoPill);
    autoCapture = Boolean(res.autoCapture);
  });
  chrome.storage.onChanged.addListener((changes) => {
    if (changes.showVideoPill) {
      showPill = Boolean(changes.showVideoPill.newValue);
      if (!showPill && pillEl) pillEl.style.display = "none";
    }
    if (changes.autoCapture) {
      autoCapture = Boolean(changes.autoCapture.newValue);
    }
  });

  // Track Alt key so holding Alt bypasses DGDM interception cleanly
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key === "Alt") {
        altHeld = true;
        chrome.runtime.sendMessage({ action: "altKeyState", pressed: true }).catch(() => {});
      }
    },
    true
  );
  window.addEventListener(
    "keyup",
    (e) => {
      if (e.key === "Alt") {
        altHeld = false;
        chrome.runtime.sendMessage({ action: "altKeyState", pressed: false }).catch(() => {});
      }
    },
    true
  );

  // Intercept direct download link clicks before the browser opens its Save-As dialog
  const DIRECT_EXT_RE = /\.(exe|msi|msix|appx|zip|rar|7z|tar|gz|bz2|xz|iso|cab|mp4|mkv|webm|avi|mov|flv|mp3|flac|wav|m4a|pdf|torrent|apk|dmg)$/i;

  document.addEventListener(
    "click",
    (e) => {
      if (!autoCapture || altHeld || e.defaultPrevented) return;
      if (e.button !== 0 || e.ctrlKey || e.shiftKey || e.metaKey || e.altKey) return;
      const anchor = e.target && e.target.closest ? e.target.closest("a[href]") : null;
      if (!anchor) return;
      const href = anchor.href || "";
      if (!href.startsWith("http://") && !href.startsWith("https://") && !href.startsWith("magnet:")) {
        return;
      }
      if (href.startsWith("http://127.0.0.1:") || href.startsWith("http://localhost:")) return;

      const pathOnly = href.split("?")[0].split("#")[0];
      const hasDownloadAttr = anchor.hasAttribute("download");
      if (!hasDownloadAttr && !DIRECT_EXT_RE.test(pathOnly) && !href.startsWith("magnet:")) {
        return;
      }

      e.preventDefault();
      e.stopPropagation();
      chrome.runtime.sendMessage({
        action: "sendToDgdm",
        url: href,
        filename: (anchor.getAttribute("download") || "").trim(),
        referer: window.location.href
      }).catch(() => {});
    },
    true
  );

  // Subtle floating "Download with DGDM" pill on hovered HTML5 <video> elements
  let pillEl = null;
  let activeVideo = null;
  let hideTimer = null;

  const PLATFORM_HOSTS = [
    "youtube.com", "youtu.be", "tiktok.com", "instagram.com", "facebook.com", "fb.watch",
    "x.com", "twitter.com", "reddit.com", "twitch.tv", "vimeo.com", "dailymotion.com",
    "bilibili.com", "rumble.com", "kick.com", "threads.net", "threads.com", "streamable.com",
    "loom.com", "soundcloud.com", "bandcamp.com", "odysee.com", "vk.com", "vkvideo.ru"
  ];

  function isPlatformHost() {
    const host = window.location.hostname.toLowerCase();
    return PLATFORM_HOSTS.some((d) => host === d || host.endsWith("." + d));
  }

  function resolvePlatformVideoUrl(videoEl) {
    if (!videoEl || !videoEl.closest) return "";
    const host = window.location.hostname.toLowerCase();
    const path = window.location.pathname || "";

    if (host.includes("youtube.com") || host.includes("youtu.be")) {
      if (path.startsWith("/watch") || path.startsWith("/shorts/") || path.startsWith("/live/")) {
        return window.location.href;
      }
      const directAnchor = videoEl.closest('a[href*="/watch"], a[href*="/shorts/"], a[href*="/live/"]');
      if (directAnchor && directAnchor.href) return directAnchor.href;
      const card = videoEl.closest(
        "ytd-video-preview, ytd-rich-item-renderer, ytd-video-renderer, ytd-compact-video-renderer, ytd-grid-video-renderer, ytd-reel-item-renderer, ytd-rich-grid-media"
      );
      const previewRoot = card || document.querySelector("ytd-video-preview");
      const link = previewRoot
        ? previewRoot.querySelector('a[href*="/watch"], a[href*="/shorts/"], a[href*="/live/"]')
        : null;
      return (link && link.href) || window.location.href;
    }

    if (host.includes("tiktok.com")) {
      if (path.includes("/video/")) return window.location.href;
      const card = videoEl.closest('[data-e2e="recommend-list-item-container"], [class*="DivItemContainer"], article, div');
      const link = card && card.querySelector('a[href*="/video/"]');
      return (link && link.href) || window.location.href;
    }

    if (host.includes("instagram.com") || host.includes("threads.net") || host.includes("threads.com")) {
      if (/^\/(reel|reels|p|tv)\//.test(path)) return window.location.href;
      const card = videoEl.closest("article, div[role='presentation'], section") || videoEl.parentElement;
      const link = card && card.querySelector('a[href*="/reel/"], a[href*="/p/"], a[href*="/tv/"], a[href*="/post/"]');
      return (link && link.href) || window.location.href;
    }

    if (host === "x.com" || host.endsWith(".x.com") || host.includes("twitter.com")) {
      if (path.includes("/status/")) return window.location.href;
      const tweet = videoEl.closest('article[data-testid="tweet"], article');
      const link = tweet && tweet.querySelector('a[href*="/status/"]');
      return (link && link.href) || window.location.href;
    }

    if (host.includes("reddit.com")) {
      if (path.includes("/comments/")) return window.location.href;
      const post = videoEl.closest("shreddit-post, [data-testid='post-container'], article");
      const link = post && post.querySelector('a[href*="/comments/"]');
      return (link && link.href) || window.location.href;
    }

    if (host.includes("facebook.com")) {
      if (/\/(watch|reel|videos|share)\b/.test(path)) return window.location.href;
      const card = videoEl.closest('[role="article"], div');
      const link = card && card.querySelector('a[href*="/reel/"], a[href*="/videos/"], a[href*="/watch"]');
      return (link && link.href) || window.location.href;
    }

    return isPlatformHost() ? window.location.href : "";
  }

  function ensurePill() {
    if (pillEl) return pillEl;
    pillEl = document.createElement("button");
    pillEl.type = "button";
    pillEl.textContent = "↓ Download with DGDM";
    Object.assign(pillEl.style, {
      position: "fixed",
      zIndex: "2147483647",
      display: "none",
      padding: "5px 10px",
      borderRadius: "6px",
      border: "1px solid rgba(56,189,248,0.65)",
      background: "rgba(13,17,23,0.90)",
      color: "#F0F6FC",
      fontFamily: "Segoe UI, system-ui, sans-serif",
      fontSize: "12px",
      fontWeight: "600",
      cursor: "pointer",
      boxShadow: "0 4px 12px rgba(0,0,0,0.45)",
      backdropFilter: "blur(6px)"
    });
    pillEl.addEventListener("mouseenter", () => {
      if (hideTimer) clearTimeout(hideTimer);
    });
    pillEl.addEventListener("mouseleave", () => {
      scheduleHide();
    });
    pillEl.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const src = activeVideo && (activeVideo.currentSrc || activeVideo.src);
      const isBlob = !src || src.startsWith("blob:") || src.startsWith("mediasource:");
      const onPlatform = isPlatformHost();
      const platformUrl = (isBlob || onPlatform) ? resolvePlatformVideoUrl(activeVideo) : "";
      const useYtdlp = Boolean(isBlob || onPlatform);
      const targetUrl = platformUrl || (isBlob ? window.location.href : src);
      chrome.runtime.sendMessage({
        action: "sendToDgdm",
        url: targetUrl,
        referer: platformUrl || window.location.href,
        ytdlp: useYtdlp
      });
    });
    document.documentElement.appendChild(pillEl);
    return pillEl;
  }

  function positionPill(video) {
    const rect = video.getBoundingClientRect();
    if (rect.width < 120 || rect.height < 80) return;
    const pill = ensurePill();
    pill.style.top = `${Math.max(8, rect.top + 10)}px`;
    pill.style.left = `${Math.max(8, rect.right - 165)}px`;
    pill.style.display = "block";
  }

  function scheduleHide() {
    if (hideTimer) clearTimeout(hideTimer);
    hideTimer = setTimeout(() => {
      if (pillEl) pillEl.style.display = "none";
    }, 500);
  }

  document.addEventListener(
    "mouseover",
    (e) => {
      if (!showPill) return;
      const vid = e.target && e.target.closest ? e.target.closest("video") : null;
      if (vid) {
        if (hideTimer) clearTimeout(hideTimer);
        activeVideo = vid;
        positionPill(vid);
      }
    },
    true
  );

  document.addEventListener(
    "mouseout",
    (e) => {
      if (e.target && e.target.tagName === "VIDEO") {
        scheduleHide();
      }
    },
    true
  );

  // Page link collector for Batch / Site Grabber
  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg.action !== "collectPageLinks") return false;
    const seen = new Set();
    const links = [];
    const pushLink = (url, name = "") => {
      if (!url || seen.has(url)) return;
      if (!url.startsWith("http://") && !url.startsWith("https://") && !url.startsWith("magnet:")) return;
      seen.add(url);
      links.push({ url, filename: name });
    };

    document.querySelectorAll("a[href]").forEach((a) => {
      pushLink(a.href, (a.getAttribute("download") || a.textContent || "").trim().slice(0, 120));
    });
    document.querySelectorAll("video[src], video source[src], audio[src]").forEach((m) => {
      pushLink(m.src);
    });
    sendResponse({ links: links.slice(0, 300) });
    return false;
  });
})();
