(() => {
  // CRITICAL: Only run in the top-level document, never inside embedded iframes.
  if (window.top !== window.self) return;
  if (window.__YTM_CHROME_INIT__) return;
  window.__YTM_CHROME_INIT__ = true;

  const isYtmHost = () => window.location.hostname === "music.youtube.com";

  const sendIpc = (payload) => {
    try {
      if (window.ipc && typeof window.ipc.postMessage === "function") {
        window.ipc.postMessage(JSON.stringify(payload));
      }
    } catch (_) {
      // Ignore transient IPC errors during navigation transitions.
    }
  };

  let isMac = /mac/i.test(
    String(navigator.platform || navigator.userAgent || "")
  );
  let isMaximized = false;
  let isFocused = document.hasFocus();
  let isDomFullscreen = Boolean(document.fullscreenElement);
  let isYtmInAppFullscreen = false;

  // 0. Suppress browser "Leave site?" ("Siteden çıkılsın mı?") beforeunload
  //    confirmation prompts so in-app navigation and closing stay seamless.
  try {
    const origAddEventListener = EventTarget.prototype.addEventListener;
    EventTarget.prototype.addEventListener = function (type, listener, options) {
      if (this === window && String(type).toLowerCase() === "beforeunload") {
        return;
      }
      return origAddEventListener.call(this, type, listener, options);
    };
    Object.defineProperty(window, "onbeforeunload", {
      configurable: true,
      get() {
        return null;
      },
      set() {},
    });
  } catch (_) {}

  const STYLE_ID = "ytm-desktop-frameless-style";
  const CONTROLS_HOST_ID = "ytm-win-controls-host";
  const RESIZE_HOST_ID = "ytm-resize-edges-host";

  // 1. Inject minimal YouTube Music nav-bar gutter CSS + sleek dark scrollbar
  //    that starts strictly below the 64px header (music.youtube.com only).
  const ensureYtmStyle = () => {
    if (!isYtmHost()) return;
    if (document.getElementById(STYLE_ID)) return;

    const style = document.createElement("style");
    style.id = STYLE_ID;
    const navGutterCss = isMac
      ? `
      ytmusic-nav-bar .left-content.ytmusic-nav-bar,
      ytmusic-nav-bar #left-content {
        padding-left: 72px !important;
      }
      `
      : `
      ytmusic-nav-bar .right-content.ytmusic-nav-bar,
      ytmusic-nav-bar #right-content {
        margin-right: 104px !important;
      }
      @media (max-width: 640px) {
        ytmusic-nav-bar .right-content.ytmusic-nav-bar,
        ytmusic-nav-bar #right-content {
          margin-right: 96px !important;
        }
      }
      `;
    style.textContent = `
      ${navGutterCss}
      ytmusic-nav-bar {
        user-select: none;
        -webkit-user-select: none;
      }
      ytmusic-nav-bar ytmusic-search-box,
      ytmusic-nav-bar input {
        user-select: text;
        -webkit-user-select: text;
      }

      /* Re-enable custom ::-webkit-scrollbar in Chromium 121+ (YouTube Music
         sets standard scrollbar-color which otherwise disables ::-webkit-scrollbar).
         A 64px transparent top spacer pushes the vertical viewport scrollbar
         strictly below the 64px ytmusic-nav-bar header so it never intrudes
         next to the window controls. */
      :root,
      html,
      body,
      ytmusic-app,
      ytmusic-app-layout {
        scrollbar-color: auto !important;
        scrollbar-width: auto !important;
      }
      ::-webkit-scrollbar {
        width: 10px !important;
        height: 10px !important;
        background: transparent !important;
      }
      ::-webkit-scrollbar-track {
        background: transparent !important;
      }
      html::-webkit-scrollbar,
      body::-webkit-scrollbar {
        width: 10px !important;
        height: 10px !important;
        background: #030303 !important;
      }
      html::-webkit-scrollbar-track,
      body::-webkit-scrollbar-track {
        background: #030303 !important;
        margin-bottom: 6px !important;
      }
      html::-webkit-scrollbar-button:vertical:start:decrement,
      body::-webkit-scrollbar-button:vertical:start:decrement {
        display: block !important;
        height: 64px !important;
        width: 10px !important;
        background: transparent !important;
      }
      html::-webkit-scrollbar-button:vertical:end:increment,
      body::-webkit-scrollbar-button:vertical:end:increment,
      html::-webkit-scrollbar-button:vertical:start:increment,
      body::-webkit-scrollbar-button:vertical:start:increment,
      html::-webkit-scrollbar-button:vertical:end:decrement,
      body::-webkit-scrollbar-button:vertical:end:decrement,
      html::-webkit-scrollbar-button:horizontal,
      body::-webkit-scrollbar-button:horizontal,
      html::-webkit-scrollbar-corner,
      body::-webkit-scrollbar-corner {
        display: none !important;
        width: 0 !important;
        height: 0 !important;
        background: transparent !important;
      }
      html::-webkit-scrollbar-thumb,
      body::-webkit-scrollbar-thumb {
        background-color: rgba(255, 255, 255, 0.18) !important;
        border-radius: 999px !important;
        border: 3px solid #030303 !important;
        min-height: 44px !important;
      }
      html::-webkit-scrollbar-thumb:hover,
      body::-webkit-scrollbar-thumb:hover {
        background-color: rgba(255, 255, 255, 0.36) !important;
        border: 2px solid #030303 !important;
      }
      html::-webkit-scrollbar-thumb:active,
      body::-webkit-scrollbar-thumb:active {
        background-color: rgba(255, 255, 255, 0.50) !important;
        border: 2px solid #030303 !important;
      }

      /* Matching dark thin scrollbars for inner containers (guide, queue, etc.) */
      * {
        scrollbar-color: auto !important;
        scrollbar-width: auto !important;
      }
      *::-webkit-scrollbar {
        width: 8px;
        height: 8px;
      }
      *::-webkit-scrollbar-track {
        background: transparent;
      }
      *::-webkit-scrollbar-thumb {
        background-color: rgba(255, 255, 255, 0.16);
        border-radius: 999px;
        border: 2px solid transparent;
        background-clip: content-box;
      }
      *::-webkit-scrollbar-thumb:hover {
        background-color: rgba(255, 255, 255, 0.32);
      }
      *::-webkit-scrollbar-button,
      *::-webkit-scrollbar-corner {
        display: none;
        width: 0;
        height: 0;
        background: transparent;
      }
    `;
    (document.head || document.documentElement).appendChild(style);
  };

  // 2. Shadow DOM host for subtle Minimize (−) and Close (×) buttons ONLY.
  //    Strictly NO maximize button anywhere.
  let controlsBarEl = null;
  let minBtnEl = null;
  let closeBtnEl = null;
  let localeLabels = { min: "Minimize", close: "Close" };

  const SVG_NS = "http://www.w3.org/2000/svg";

  const createSvgIcon = (kind) => {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", "1.65");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("aria-hidden", "true");

    if (kind === "minimize") {
      const line = document.createElementNS(SVG_NS, "line");
      line.setAttribute("x1", "2.8");
      line.setAttribute("y1", "8");
      line.setAttribute("x2", "13.2");
      line.setAttribute("y2", "8");
      svg.appendChild(line);
    } else {
      const path = document.createElementNS(SVG_NS, "path");
      path.setAttribute("d", "M3.4 3.4L12.6 12.6M12.6 3.4L3.4 12.6");
      svg.appendChild(path);
    }
    return svg;
  };

  const ensureControlsHost = () => {
    if (isMac) return null;
    const existing = document.getElementById(CONTROLS_HOST_ID);
    if (existing) return existing;

    const host = document.createElement("div");
    host.id = CONTROLS_HOST_ID;
    host.style.cssText =
      "position:fixed;top:0;right:0;width:0;height:0;z-index:2147483640;pointer-events:none;";

    const shadow = host.attachShadow({ mode: "open" });
    const onYtm = isYtmHost();

    const style = document.createElement("style");
    style.textContent = `
      :host {
        all: initial;
      }
      .bar {
        position: fixed;
        top: 6px;
        right: 12px;
        height: 40px;
        display: flex;
        align-items: center;
        gap: 6px;
        pointer-events: none;
        z-index: 2147483640;
        transition: opacity 140ms ease;
        ${
          onYtm
            ? ""
            : `
          padding: 2px 5px;
          border-radius: 999px;
          background: rgba(20, 20, 20, 0.78);
          backdrop-filter: blur(8px);
          -webkit-backdrop-filter: blur(8px);
          border: 1px solid rgba(255, 255, 255, 0.14);
          box-shadow: 0 2px 10px rgba(0, 0, 0, 0.30);
          pointer-events: auto;
        `
        }
      }
      .bar.unfocused {
        opacity: 0.62;
      }
      .bar.ytm-fullscreen {
        opacity: 0.08;
      }
      .bar.ytm-fullscreen:hover {
        opacity: 1;
      }
      .bar.hidden {
        display: none !important;
      }
      .divider {
        width: 1px;
        height: 20px;
        background: rgba(255, 255, 255, 0.12);
        margin-right: 4px;
        pointer-events: none;
      }
      button {
        width: 38px;
        height: 38px;
        border-radius: 50%;
        border: none;
        outline: none;
        padding: 0;
        margin: 0;
        display: inline-flex;
        align-items: center;
        justify-content: center;
        background: transparent;
        color: ${onYtm ? "rgba(255, 255, 255, 0.52)" : "rgba(255, 255, 255, 0.82)"};
        cursor: default;
        pointer-events: auto;
        -webkit-user-select: none;
        user-select: none;
        transition: background-color 140ms ease, color 140ms ease, opacity 140ms ease, transform 100ms ease;
      }
      button svg {
        width: 17px;
        height: 17px;
        display: block;
        pointer-events: none;
      }
      button.min:hover {
        background: rgba(255, 255, 255, 0.12);
        color: rgba(255, 255, 255, 0.96);
      }
      button.min:active {
        background: rgba(255, 255, 255, 0.20);
        transform: scale(0.94);
      }
      button.close:hover {
        background: rgba(232, 17, 35, 0.28);
        color: #ff6b6b;
      }
      button.close:active {
        background: rgba(232, 17, 35, 0.42);
        color: #ff8a8a;
        transform: scale(0.94);
      }
    `;

    const bar = document.createElement("div");
    bar.className = "bar";
    controlsBarEl = bar;

    if (onYtm) {
      const divider = document.createElement("span");
      divider.className = "divider";
      divider.setAttribute("aria-hidden", "true");
      bar.appendChild(divider);
    }

    const minBtn = document.createElement("button");
    minBtn.type = "button";
    minBtn.className = "min";
    minBtn.tabIndex = -1;
    minBtn.title = localeLabels.min;
    minBtn.setAttribute("aria-label", localeLabels.min);
    minBtn.appendChild(createSvgIcon("minimize"));
    minBtnEl = minBtn;
    minBtn.addEventListener("mousedown", (e) => {
      e.stopPropagation();
    });
    minBtn.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      sendIpc({ type: "minimize" });
    });

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "close";
    closeBtn.tabIndex = -1;
    closeBtn.title = localeLabels.close;
    closeBtn.setAttribute("aria-label", localeLabels.close);
    closeBtn.appendChild(createSvgIcon("close"));
    closeBtnEl = closeBtn;
    closeBtn.addEventListener("mousedown", (e) => {
      e.stopPropagation();
    });
    closeBtn.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      sendIpc({ type: "close" });
    });

    bar.appendChild(minBtn);
    bar.appendChild(closeBtn);
    shadow.appendChild(style);
    shadow.appendChild(bar);
    document.documentElement.appendChild(host);
    updateControlsAppearance();
    return host;
  };

  // 3. Shadow DOM host for invisible 8-edge/corner resize strips (5px edges,
  //    10x10px corners) driving native Win32 drag_resize_window.
  let resizeContainerEl = null;

  const ensureResizeHost = () => {
    if (isMac) return null;
    const existing = document.getElementById(RESIZE_HOST_ID);
    if (existing) return existing;

    const host = document.createElement("div");
    host.id = RESIZE_HOST_ID;
    host.style.cssText =
      "position:fixed;inset:0;z-index:2147483647;pointer-events:none;";

    const shadow = host.attachShadow({ mode: "open" });

    const style = document.createElement("style");
    style.textContent = `
      :host {
        all: initial;
      }
      .edges {
        position: fixed;
        inset: 0;
        pointer-events: none;
        z-index: 2147483647;
      }
      .edges.disabled {
        display: none !important;
      }
      .edge {
        position: fixed;
        pointer-events: auto;
        background: transparent;
        -webkit-user-select: none;
        user-select: none;
      }
      .n  { top: 0; left: 10px; right: 10px; height: 5px; cursor: ns-resize; }
      .s  { bottom: 0; left: 10px; right: 10px; height: 5px; cursor: ns-resize; }
      .w  { left: 0; top: 10px; bottom: 10px; width: 5px; cursor: ew-resize; }
      .e  { right: 0; top: 10px; bottom: 10px; width: 5px; cursor: ew-resize; }
      .nw { top: 0; left: 0; width: 10px; height: 10px; cursor: nwse-resize; }
      .ne { top: 0; right: 0; width: 10px; height: 10px; cursor: nesw-resize; }
      .sw { bottom: 0; left: 0; width: 10px; height: 10px; cursor: nesw-resize; }
      .se { bottom: 0; right: 0; width: 10px; height: 10px; cursor: nwse-resize; }
    `;

    const container = document.createElement("div");
    container.className = "edges";
    resizeContainerEl = container;

    const specs = [
      ["n", "North"],
      ["s", "South"],
      ["w", "West"],
      ["e", "East"],
      ["nw", "NorthWest"],
      ["ne", "NorthEast"],
      ["sw", "SouthWest"],
      ["se", "SouthEast"],
    ];

    for (const [cls, dir] of specs) {
      const el = document.createElement("div");
      el.className = `edge ${cls}`;
      el.dataset.dir = dir;
      el.addEventListener("mousedown", (e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.stopPropagation();
        sendIpc({ type: "start_resize", dir });
      });
      container.appendChild(el);
    }

    shadow.appendChild(style);
    shadow.appendChild(container);
    document.documentElement.appendChild(host);
    updateResizeVisibility();
    return host;
  };

  const updateResizeVisibility = () => {
    if (!resizeContainerEl) return;
    const shouldDisable = isMaximized || isDomFullscreen;
    resizeContainerEl.classList.toggle("disabled", shouldDisable);
  };

  const updateControlsAppearance = () => {
    if (!controlsBarEl) return;
    controlsBarEl.classList.toggle("hidden", isDomFullscreen);
    controlsBarEl.classList.toggle("unfocused", !isFocused);
    controlsBarEl.classList.toggle(
      "ytm-fullscreen",
      !isDomFullscreen && isYtmInAppFullscreen
    );
  };

  const detectYtmInAppFullscreen = () => {
    if (!isYtmHost()) return false;
    const layout = document.querySelector("ytmusic-app-layout");
    if (layout && layout.hasAttribute("player-fullscreened")) return true;
    const player = document.querySelector(
      'ytmusic-player[player-ui-state="FULLSCREEN"]'
    );
    return Boolean(player);
  };

  const syncFullscreenState = () => {
    isDomFullscreen = Boolean(document.fullscreenElement);
    isYtmInAppFullscreen = detectYtmInAppFullscreen();
    updateResizeVisibility();
    updateControlsAppearance();
  };

  // Hooks called by Rust on WindowEvent::Resized / Focused / PageLoadEvent.
  window.__ytmSetPlatform = (platform) => {
    const nextIsMac = platform === "macos";
    if (nextIsMac === isMac) return;
    isMac = nextIsMac;
    const existingStyle = document.getElementById(STYLE_ID);
    if (existingStyle) existingStyle.remove();
    if (isMac) {
      const c = document.getElementById(CONTROLS_HOST_ID);
      if (c) c.remove();
      const r = document.getElementById(RESIZE_HOST_ID);
      if (r) r.remove();
      controlsBarEl = null;
      resizeContainerEl = null;
    }
    ensureYtmStyle();
    if (!isMac) {
      ensureControlsHost();
      ensureResizeHost();
    }
  };

  window.__ytmSetMaximized = (maximized) => {
    isMaximized = Boolean(maximized);
    updateResizeVisibility();
  };

  window.__ytmSetFocused = (focused) => {
    isFocused = Boolean(focused);
    updateControlsAppearance();
  };

  window.__ytmSetLocale = (minLabel, closeLabel) => {
    if (typeof minLabel === "string" && minLabel) localeLabels.min = minLabel;
    if (typeof closeLabel === "string" && closeLabel) {
      localeLabels.close = closeLabel;
    }
    if (minBtnEl) {
      minBtnEl.title = localeLabels.min;
      minBtnEl.setAttribute("aria-label", localeLabels.min);
    }
    if (closeBtnEl) {
      closeBtnEl.title = localeLabels.close;
      closeBtnEl.setAttribute("aria-label", localeLabels.close);
    }
  };

  // 4. Interactive target detection via composedPath() (Polymer/Shadow DOM safe).
  const INTERACTIVE_SELECTOR = [
    "a",
    "button",
    "input",
    "textarea",
    "select",
    "label",
    "summary",
    '[role="button"]',
    '[role="link"]',
    '[role="textbox"]',
    '[role="combobox"]',
    '[role="searchbox"]',
    '[role="menuitem"]',
    '[role="tab"]',
    '[contenteditable="true"]',
    '[tabindex]:not([tabindex="-1"])',
    "ytmusic-search-box",
    "ytmusic-cast-button",
    "ytmusic-settings-button",
    "ytmusic-guide-entry-renderer",
    "yt-icon-button",
    "tp-yt-paper-icon-button",
    "tp-yt-paper-button",
    "yt-button-renderer",
    "yt-button-shape",
    ".sign-in-link",
    "#avatar-btn",
    `#${CONTROLS_HOST_ID}`,
    `#${RESIZE_HOST_ID}`,
  ].join(",");

  const isInteractiveTarget = (event) => {
    const path =
      typeof event.composedPath === "function"
        ? event.composedPath()
        : [event.target];

    for (const node of path) {
      if (!node || node.nodeType !== Node.ELEMENT_NODE) continue;
      if (node.id === CONTROLS_HOST_ID || node.id === RESIZE_HOST_ID) {
        return true;
      }
      if (
        typeof node.matches === "function" &&
        node.matches(INTERACTIVE_SELECTOR)
      ) {
        return true;
      }
    }
    return false;
  };

  const inHeaderDragBand = (event) => {
    const maxY = isYtmHost() ? 64 : 48;
    if (event.clientY < 0 || event.clientY > maxY) return false;
    // Leave the outer 5px strip to the resize overlay when not maximized.
    if (!isMaximized) {
      if (
        event.clientY <= 5 ||
        event.clientX <= 5 ||
        event.clientX >= window.innerWidth - 5
      ) {
        return false;
      }
    }
    return true;
  };

  // 5. Drag vs. Double-Click coordination:
  //    Defers start_drag until cursor moves >= 4px so Win32's modal move loop
  //    never swallows the 2nd click of a double-click maximize/restore gesture.
  let pendingDrag = null;
  let lastClick = { t: 0, x: 0, y: 0 };

  window.addEventListener(
    "mousedown",
    (e) => {
      if (e.button !== 0 || isDomFullscreen) return;
      if (!inHeaderDragBand(e) || isInteractiveTarget(e)) {
        pendingDrag = null;
        return;
      }

      const now = Date.now();
      const isDoubleClick =
        e.detail === 2 ||
        (now - lastClick.t < 350 &&
          Math.hypot(e.screenX - lastClick.x, e.screenY - lastClick.y) <= 5);

      if (isDoubleClick) {
        e.preventDefault();
        lastClick.t = 0;
        pendingDrag = null;
        sendIpc({ type: "toggle_maximize" });
        return;
      }

      lastClick = { t: now, x: e.screenX, y: e.screenY };
      pendingDrag = { x: e.screenX, y: e.screenY };
    },
    true
  );

  window.addEventListener(
    "mousemove",
    (e) => {
      if (!pendingDrag) return;
      if ((e.buttons & 1) === 0) {
        pendingDrag = null;
        return;
      }
      if (
        Math.hypot(e.screenX - pendingDrag.x, e.screenY - pendingDrag.y) >= 4
      ) {
        pendingDrag = null;
        sendIpc({ type: "start_drag" });
      }
    },
    true
  );

  const clearPendingDrag = () => {
    pendingDrag = null;
  };
  window.addEventListener("mouseup", clearPendingDrag, true);
  window.addEventListener("blur", () => {
    clearPendingDrag();
    isFocused = false;
    updateControlsAppearance();
  });
  window.addEventListener("focus", () => {
    isFocused = true;
    updateControlsAppearance();
  });

  document.addEventListener("fullscreenchange", syncFullscreenState, true);

  // 6. Live YouTube Music playback reporter for Discord Rich Presence.
  //    Strictly reports `playing: true` only while a non-ad track is actively
  //    playing, and clears immediately on pause/end/unload.
  let rpcEnabled = true;
  let lastMediaSnapshot = null;
  let trackedVideoEl = null;
  const VIDEO_EVENTS = [
    "play",
    "playing",
    "pause",
    "ended",
    "seeked",
    "loadedmetadata",
    "durationchange",
  ];
  const onVideoEvent = (ev) => {
    if (!rpcEnabled) return;
    pushPlaybackState(ev && ev.type === "seeked");
  };

  const upgradeArtworkUrl = (raw) => {
    if (!raw || typeof raw !== "string") return null;
    if (!raw.startsWith("https://")) return null;
    return raw.replace(/=w\d+-h\d+/i, "=w544-h544");
  };

  const extractBestArtwork = (meta) => {
    if (meta && Array.isArray(meta.artwork) && meta.artwork.length > 0) {
      let best = meta.artwork[0];
      let bestArea = 0;
      for (const item of meta.artwork) {
        if (!item || !item.src) continue;
        const m = String(item.sizes || "").match(/(\d+)x(\d+)/);
        const area = m ? Number(m[1]) * Number(m[2]) : 0;
        if (area >= bestArea) {
          bestArea = area;
          best = item;
        }
      }
      const upgraded = upgradeArtworkUrl(best && best.src);
      if (upgraded) return upgraded;
    }
    const img = document.querySelector("ytmusic-player-bar img.image");
    return upgradeArtworkUrl(img && img.src);
  };

  const extractVideoId = (artworkUrl) => {
    try {
      const player = document.getElementById("movie_player");
      if (player && typeof player.getVideoData === "function") {
        const vd = player.getVideoData();
        if (vd && vd.video_id) return vd.video_id;
      }
    } catch (_) {}

    try {
      const ytmPlayer = document.querySelector("ytmusic-player");
      if (ytmPlayer && typeof ytmPlayer.getPlayerResponse === "function") {
        const resp = ytmPlayer.getPlayerResponse();
        const vid = resp && resp.videoDetails && resp.videoDetails.videoId;
        if (vid) return vid;
      }
    } catch (_) {}

    try {
      const urlObj = new URL(window.location.href);
      const v = urlObj.searchParams.get("v");
      if (v) return v;
    } catch (_) {}

    if (artworkUrl) {
      const m = artworkUrl.match(/\/vi\/([A-Za-z0-9_-]{11})\//);
      if (m) return m[1];
    }

    const link = document.querySelector(
      'ytmusic-player-bar a[href*="watch?v="], a.ytp-title-link[href*="v="]'
    );
    if (link && link.href) {
      try {
        const v = new URL(link.href).searchParams.get("v");
        if (v) return v;
      } catch (_) {}
    }
    return null;
  };

  const isAdPlaying = () => {
    const moviePlayer = document.getElementById("movie_player");
    if (
      moviePlayer &&
      (moviePlayer.classList.contains("ad-showing") ||
        moviePlayer.classList.contains("ad-interrupting"))
    ) {
      return true;
    }
    return Boolean(
      document.querySelector("ytmusic-player-bar .advertisement-badge")
    );
  };

  const parseClockToSecs = (text) => {
    if (!text || typeof text !== "string") return null;
    const cleaned = text.trim();
    if (!/^\d+(:\d{2}){1,2}$/.test(cleaned)) return null;
    const parts = cleaned.split(":").map(Number);
    if (parts.some((n) => !Number.isFinite(n))) return null;
    if (parts.length === 2) return parts[0] * 60 + parts[1];
    if (parts.length === 3) return parts[0] * 3600 + parts[1] * 60 + parts[2];
    return null;
  };

  // Reads the true per-song position and duration.
  // YouTube Music uses MSE gapless playback on a single <video> element, so
  // video.currentTime and video.duration accumulate across consecutive tracks
  // (e.g. 5m + 4m = 9m). Reading the player bar's own per-track clock/slider
  // first guarantees exact single-track timestamps.
  const readTrackTiming = (video) => {
    // 1. Visible player bar clock: "1:23 / 4:05" (always per-track)
    const timeInfoEl = document.querySelector(
      "ytmusic-player-bar span.time-info"
    );
    if (timeInfoEl && timeInfoEl.textContent) {
      const parts = timeInfoEl.textContent.split("/");
      if (parts.length === 2) {
        const pos = parseClockToSecs(parts[0]);
        const dur = parseClockToSecs(parts[1]);
        if (pos !== null && dur !== null && dur > 0 && pos >= 0 && pos <= dur + 2) {
          return {
            positionSecs: Math.min(pos, dur),
            durationSecs: dur,
          };
        }
      }
    }

    // 2. Player bar progress slider (aria-valuenow / aria-valuemax in seconds)
    const slider = document.querySelector("ytmusic-player-bar #progress-bar");
    if (slider) {
      const posAttr = slider.getAttribute("aria-valuenow");
      const durAttr = slider.getAttribute("aria-valuemax");
      const pos = Number(posAttr !== null ? posAttr : slider.value);
      const dur = Number(durAttr !== null ? durAttr : slider.max);
      if (
        Number.isFinite(pos) &&
        Number.isFinite(dur) &&
        dur > 0 &&
        pos >= 0 &&
        pos <= dur + 2
      ) {
        return {
          positionSecs: Math.min(pos, dur),
          durationSecs: dur,
        };
      }
    }

    // 3. YouTube internal player API (per-video normalized time)
    try {
      const moviePlayer = document.getElementById("movie_player");
      if (
        moviePlayer &&
        typeof moviePlayer.getCurrentTime === "function" &&
        typeof moviePlayer.getDuration === "function"
      ) {
        const pos = Number(moviePlayer.getCurrentTime());
        const dur = Number(moviePlayer.getDuration());
        if (
          Number.isFinite(pos) &&
          Number.isFinite(dur) &&
          dur > 0 &&
          pos >= 0 &&
          pos <= dur + 2
        ) {
          return {
            positionSecs: Math.min(pos, dur),
            durationSecs: dur,
          };
        }
      }
    } catch (_) {}

    // 4. Last-resort fallback to raw <video> element
    const pos = Number.isFinite(video.currentTime)
      ? Math.max(0, video.currentTime)
      : 0;
    const dur = Number.isFinite(video.duration)
      ? Math.max(0, video.duration)
      : 0;
    return {
      positionSecs: dur > 0 ? Math.min(pos, dur) : pos,
      durationSecs: dur,
    };
  };

  const readPlaybackState = () => {
    if (!isYtmHost()) return { playing: false };

    const video =
      document.querySelector("video.video-stream.html5-main-video") ||
      document.querySelector("video");
    if (!video || video.paused || video.ended || video.readyState < 2) {
      return { playing: false };
    }
    if (isAdPlaying()) {
      return { playing: false };
    }

    const meta =
      navigator.mediaSession && navigator.mediaSession.metadata
        ? navigator.mediaSession.metadata
        : null;

    const titleEl = document.querySelector(
      "ytmusic-player-bar .title.ytmusic-player-bar"
    );
    const bylineEl = document.querySelector(
      "ytmusic-player-bar .byline.ytmusic-player-bar"
    );

    const title = (
      (meta && meta.title) ||
      (titleEl && titleEl.textContent) ||
      ""
    ).trim();
    if (!title) {
      return { playing: false };
    }

    let artist = (meta && meta.artist ? String(meta.artist) : "").trim();
    let album = (meta && meta.album ? String(meta.album) : "").trim();

    if (!artist && bylineEl && bylineEl.textContent) {
      const parts = bylineEl.textContent
        .split("•")
        .map((s) => s.trim())
        .filter(Boolean);
      if (parts.length > 0) artist = parts[0];
      if (!album && parts.length > 1 && !/^\d{4}$/.test(parts[1])) {
        album = parts[1];
      }
    }

    const artworkUrl = extractBestArtwork(meta);
    const videoId = extractVideoId(artworkUrl);
    const trackUrl = videoId
      ? `https://music.youtube.com/watch?v=${encodeURIComponent(videoId)}`
      : null;

    const { positionSecs, durationSecs } = readTrackTiming(video);

    return {
      playing: true,
      title,
      artist,
      album: album || null,
      artwork_url: artworkUrl,
      track_url: trackUrl,
      position_secs: positionSecs,
      duration_secs: durationSecs,
    };
  };

  const pushPlaybackState = (force = false) => {
    if (!isYtmHost() || !rpcEnabled) return;
    const next = readPlaybackState();
    const now = Date.now();

    if (!next.playing) {
      if (force || !lastMediaSnapshot || lastMediaSnapshot.playing) {
        lastMediaSnapshot = { playing: false, sentAt: now };
        sendIpc({ type: "media_state", playing: false });
      }
      return;
    }

    // During a gapless track handoff, the title can update a fraction of a
    // second before the player bar clock resets from the previous track's end.
    // Skip that transient frame so Discord receives the clean 0:00 / new_dur.
    const trackChanged =
      Boolean(lastMediaSnapshot && lastMediaSnapshot.playing) &&
      (lastMediaSnapshot.title !== next.title ||
        lastMediaSnapshot.track_url !== next.track_url);
    if (
      trackChanged &&
      next.duration_secs > 10 &&
      next.position_secs >= next.duration_secs - 1.5
    ) {
      return;
    }

    let shouldSend = force || !lastMediaSnapshot || !lastMediaSnapshot.playing;
    if (!shouldSend && lastMediaSnapshot) {
      const metaChanged =
        lastMediaSnapshot.title !== next.title ||
        lastMediaSnapshot.artist !== next.artist ||
        lastMediaSnapshot.album !== next.album ||
        lastMediaSnapshot.artwork_url !== next.artwork_url ||
        lastMediaSnapshot.track_url !== next.track_url ||
        Math.abs(lastMediaSnapshot.duration_secs - next.duration_secs) > 1.5;

      const elapsed = (now - lastMediaSnapshot.sentAt) / 1000;
      const expectedPos = lastMediaSnapshot.position_secs + elapsed;
      const seeked = Math.abs(next.position_secs - expectedPos) >= 2.5;

      shouldSend = metaChanged || seeked;
    }

    if (shouldSend) {
      lastMediaSnapshot = { ...next, sentAt: now };
      sendIpc({ type: "media_state", ...next });
    }
  };

  const bindVideoListeners = () => {
    if (!isYtmHost()) return;
    const video =
      document.querySelector("video.video-stream.html5-main-video") ||
      document.querySelector("video");
    if (video === trackedVideoEl) return;

    if (trackedVideoEl) {
      for (const ev of VIDEO_EVENTS) {
        trackedVideoEl.removeEventListener(ev, onVideoEvent);
      }
      trackedVideoEl = null;
    }
    if (!video) return;
    trackedVideoEl = video;

    for (const ev of VIDEO_EVENTS) {
      video.addEventListener(ev, onVideoEvent);
    }
  };

  window.__ytmSetRpcEnabled = (enabled) => {
    const next = Boolean(enabled);
    if (rpcEnabled === next) return;
    rpcEnabled = next;
    if (!rpcEnabled) {
      lastMediaSnapshot = null;
    } else if (isYtmHost()) {
      bindVideoListeners();
      pushPlaybackState(true);
    }
  };

  if (isYtmHost()) {
    window.setInterval(() => {
      if (!rpcEnabled) return;
      try {
        bindVideoListeners();
        pushPlaybackState(false);
      } catch (_) {}
    }, 1000);
    window.addEventListener("pagehide", () => {
      if (rpcEnabled) {
        sendIpc({ type: "media_state", playing: false });
      }
    });
  }

  // 7. Mount & keep alive across Polymer SPA mutations and initial page loads.
  let layoutObserver = null;
  let observedLayoutEl = null;

  const attachLayoutObserver = () => {
    if (!isYtmHost()) return;
    const layout = document.querySelector("ytmusic-app-layout");
    if (!layout) {
      if (layoutObserver) {
        layoutObserver.disconnect();
        layoutObserver = null;
        observedLayoutEl = null;
      }
      return;
    }
    if (layout === observedLayoutEl && observedLayoutEl.isConnected) return;
    if (layoutObserver) {
      layoutObserver.disconnect();
    }
    observedLayoutEl = layout;
    layoutObserver = new MutationObserver(syncFullscreenState);
    layoutObserver.observe(layout, {
      attributes: true,
      attributeFilter: ["player-fullscreened", "player-page-open"],
    });
    syncFullscreenState();
  };

  let rootObserverAttached = false;
  const rootObserver = new MutationObserver(() => {
    try {
      if (!isMac && !document.getElementById(CONTROLS_HOST_ID)) {
        controlsBarEl = null;
        ensureControlsHost();
      }
    } catch (_) {}
    try {
      if (!isMac && !document.getElementById(RESIZE_HOST_ID)) {
        resizeContainerEl = null;
        ensureResizeHost();
      }
    } catch (_) {}
    try {
      if (isYtmHost() && !document.getElementById(STYLE_ID)) {
        ensureYtmStyle();
      }
    } catch (_) {}
    try {
      if (
        isYtmHost() &&
        (!observedLayoutEl || !observedLayoutEl.isConnected)
      ) {
        attachLayoutObserver();
      }
    } catch (_) {}
  });

  const mountAll = () => {
    if (!document.documentElement) return;
    try {
      ensureYtmStyle();
    } catch (_) {}
    try {
      ensureControlsHost();
    } catch (_) {}
    try {
      ensureResizeHost();
    } catch (_) {}
    try {
      syncFullscreenState();
    } catch (_) {}
    try {
      bindVideoListeners();
    } catch (_) {}
    try {
      attachLayoutObserver();
    } catch (_) {}
    if (!rootObserverAttached) {
      rootObserverAttached = true;
      rootObserver.observe(document.documentElement, { childList: true });
    }
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mountAll, { once: true });
  }
  document.addEventListener("readystatechange", mountAll);
  mountAll();

  window.addEventListener("load", () => {
    mountAll();
    attachLayoutObserver();
  });
  setTimeout(attachLayoutObserver, 1200);
})();
