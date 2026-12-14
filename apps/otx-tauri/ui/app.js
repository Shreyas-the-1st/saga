const esc = x => String(x ?? "").replace(/[&<>"']/g,
  c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const jsArg = x => esc(JSON.stringify(String(x ?? "")));

    const { invoke, convertFileSrc } = window.__TAURI__.core;
    let appSettings = {
      hide_shorts: true,
      auto_skip_sponsors: true,
      default_max_height: 1080,
      home_topics: "tech programming documentary",
      sync_server_url: "",
      sync_vault_id: ""
    };
    let currentVideos = [];
    let cachedPlaylists = [];
    let activeSegments = [];
    let currentWatch = null;
    let activeTranscriptCues = [];
    let activeQueue = [];
    let activeQueueIndex = -1;
    let progressMap = {};
    let lastSavedProgress = 0;
    let suggestTimer = null;
    let suggestItems = [];
    let suggestIdx = -1;
    let suggestSeq = 0;

    function fixImgUrl(url) {
      if (!url) return "";
      if (url.startsWith("//")) return "https:" + url;
      return url;
    }

    function avatarHtml(url, name, sizePx) {
      const clean = fixImgUrl(url);
      const initial = (name || "?").trim().charAt(0).toUpperCase();
      if (!clean) {
        return `<div style="width:${sizePx}px;height:${sizePx}px;border-radius:50%;background:var(--mocha);color:var(--cream);display:flex;align-items:center;justify-content:center;font-weight:700;font-size:${Math.max(11, Math.floor(sizePx * 0.45))}px;flex-shrink:0;">${initial}</div>`;
      }
      return `<img src="${clean}" referrerpolicy="no-referrer" style="width:${sizePx}px;height:${sizePx}px;border-radius:50%;object-fit:cover;background:var(--mocha);flex-shrink:0;" onerror="this.outerHTML='<div style=\\'width:${sizePx}px;height:${sizePx}px;border-radius:50%;background:var(--mocha);color:var(--cream);display:flex;align-items:center;justify-content:center;font-weight:700;font-size:${Math.max(11, Math.floor(sizePx * 0.45))}px;flex-shrink:0;\\'>${initial}</div>'" />`;
    }

    function hideSuggestions() {
      const drop = document.getElementById("suggestDrop");
      clearTimeout(suggestTimer);
      suggestSeq++;
      if (drop) drop.style.display = "none";
      suggestItems = [];
      suggestIdx = -1;
    }

    function onSearchInput() {
      clearTimeout(suggestTimer);
      const q = document.getElementById("globalSearch").value.trim();
      if (!q || q.startsWith("http")) {
        hideSuggestions();
        return;
      }
      const mySeq = ++suggestSeq;
      suggestTimer = setTimeout(async () => {
        try {
          const items = await invoke("search_suggestions", { query: q });
          if (mySeq !== suggestSeq) return;
          suggestItems = items;
          suggestIdx = -1;
          renderSuggestions();
        } catch {
          hideSuggestions();
        }
      }, 180);
    }

    function renderSuggestions() {
      const drop = document.getElementById("suggestDrop");
      if (!suggestItems.length) {
        drop.style.display = "none";
        return;
      }
      drop.style.display = "flex";
      drop.innerHTML = suggestItems.map((item, i) => `
        <div class="suggest-item ${i === suggestIdx ? "active" : ""}" onclick="pickSuggestion(${i})">${esc(item)}</div>
      `).join("");
    }

    function pickSuggestion(idx) {
      const val = suggestItems[idx];
      if (!val) return;
      document.getElementById("globalSearch").value = val;
      hideSuggestions();
      runSearch();
    }

    function handleSearchKey(e) {
      if (e.key === "ArrowDown" && suggestItems.length) {
        e.preventDefault();
        suggestIdx = (suggestIdx + 1) % suggestItems.length;
        renderSuggestions();
      } else if (e.key === "ArrowUp" && suggestItems.length) {
        e.preventDefault();
        suggestIdx = (suggestIdx - 1 + suggestItems.length) % suggestItems.length;
        renderSuggestions();
      } else if (e.key === "Escape") {
        hideSuggestions();
      } else if (e.key === "Enter") {
        if (suggestIdx >= 0 && suggestItems[suggestIdx]) {
          pickSuggestion(suggestIdx);
        } else {
          hideSuggestions();
          runSearch();
        }
      }
    }

    function toggleSidebar() {
      document.body.classList.toggle("sidebar-collapsed");
    }

    function closeAllPlaylistMenus() {
      document.querySelectorAll(".pl-menu").forEach(m => m.remove());
    }

    document.addEventListener("click", (e) => {
      if (!e.target.closest(".pl-actions")) {
        closeAllPlaylistMenus();
      }
      if (!e.target.closest(".search-box")) {
        hideSuggestions();
      }
    });

    window.addEventListener("keydown", (e) => {
      const tag = document.activeElement?.tagName;
      const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
      if (e.ctrlKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        toggleSidebar();
        return;
      }
      if (!typing && e.key === "?") {
        e.preventDefault();
        document.getElementById("shortcutWrap")?.classList.toggle("open");
        return;
      }
      if (!typing && e.key === "/") {
        e.preventDefault();
        document.getElementById("globalSearch").focus();
        return;
      }
      if (typing) return;
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      if (!vid) return;
      if (e.key === " ") {
        e.preventDefault();
        vid.paused ? vid.play() : vid.pause();
      } else if (e.key.toLowerCase() === "j") {
        vid.currentTime = Math.max(0, vid.currentTime - 10);
        if (aud) aud.currentTime = vid.currentTime;
      } else if (e.key.toLowerCase() === "l") {
        vid.currentTime += 10;
        if (aud) aud.currentTime = vid.currentTime;
      } else if (e.key.toLowerCase() === "m") {
        if (aud && aud.src) aud.muted = !aud.muted;
        else vid.muted = !vid.muted;
      } else if (e.key.toLowerCase() === "f") {
        if (document.fullscreenElement) document.exitFullscreen();
        else vid.requestFullscreen();
      }
    });

    function fmtViews(n) {
      if (!n) return "";
      if (n >= 1e6) return (n / 1e6).toFixed(1) + "M views";
      if (n >= 1e3) return (n / 1e3).toFixed(1) + "K views";
      return n + " views";
    }

    function fmtDur(sec) {
      if (!sec) return "";
      const h = Math.floor(sec / 3600);
      const m = Math.floor((sec % 3600) / 60);
      const s = sec % 60;
      return h > 0
        ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
        : `${m}:${String(s).padStart(2, "0")}`;
    }

    function dockPlayerToMiniIfActive() {
      const host = document.getElementById("persistentPlayerHost");
      if (host && host.innerHTML.trim() !== "") {
        document.body.appendChild(host);
        host.style.display = "flex";
        host.className = "mini-mode";
        const miniTitle = document.getElementById("miniTitle");
        if (miniTitle && currentWatch) {
          miniTitle.style.display = "inline-block";
        }
      }
    }

    function setActiveNav(id) {
      dockPlayerToMiniIfActive();
      document.querySelectorAll(".nav-btn").forEach(b => b.classList.remove("active"));
      const el = document.getElementById(id);
      if (el) el.classList.add("active");
    }

    async function loadSettings() {
      appSettings = await invoke("get_settings");
    }

    async function refreshProgressMap() {
      progressMap = await invoke("get_progress_map").catch(() => ({}));
    }

    async function loadPlaylists() {
      cachedPlaylists = await invoke("list_playlists");
      document.getElementById("playlistNav").innerHTML = cachedPlaylists.map(pl => `
        <button id="nav-pl-${pl.id}" class="nav-btn" onclick="openPlaylist(${jsArg(pl.id)}, '${pl.name.replace(/'/g, "\\'")}')">
          <span>${pl.name}</span>
          <span style="font-size:10px;color:var(--cortado);">${pl.count}</span>
        </button>
      `).join("");
    }

    async function loadSubs() {
      const subs = await invoke("list_subscriptions");
      document.getElementById("subCount").textContent = subs.length;
      document.getElementById("subList").innerHTML = subs.map(s => `
        <div class="sub-item" onclick="openChannel(${jsArg(s.id)})">
          ${avatarHtml(s.avatar_url, s.name, 22)}
          <span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${s.name}</span>
        </div>
      `).join("");
    }

    function filterShorts(videos) {
      return appSettings.hide_shorts ? videos.filter(v => !v.is_short) : videos;
    }

    function buildPlaylistMenuHtml(videoObjExpr, triggerId) {
      return `
        <div class="pl-menu" onclick="event.stopPropagation()">
          ${cachedPlaylists.map(pl => `
            <button class="pl-menu-item" onclick="addVideoObjToPlaylist(${jsArg(pl.id)}, ${videoObjExpr}, ${jsArg(triggerId)})">
              <span>${pl.name}</span>
              <span style="font-size:10px;color:var(--cortado);">+</span>
            </button>
          `).join("")}
          <div class="pl-create-row">
            <input type="text" placeholder="New list..." onkeydown="if(event.key==='Enter') createAndAddPlaylist(this, ${videoObjExpr}, '${triggerId}')" />
            <button onclick="createAndAddPlaylist(this.previousElementSibling, ${videoObjExpr}, ${jsArg(triggerId)})">+</button>
          </div>
        </div>
      `;
    }

    function openCardPlaylistMenu(filteredIdx, btn) {
      const wrap = btn.parentElement;
      const existing = wrap.querySelector(".pl-menu");
      closeAllPlaylistMenus();
      if (existing) return;
      btn.id = `pl-btn-${filteredIdx}`;
      wrap.insertAdjacentHTML("beforeend", buildPlaylistMenuHtml(`filteredVideosCache[${filteredIdx}]`, btn.id));
    }

    function openWatchPlaylistMenu(btn) {
      const wrap = btn.parentElement;
      const existing = wrap.querySelector(".pl-menu");
      closeAllPlaylistMenus();
      if (existing) return;
      btn.id = "watch-pl-btn";
      wrap.insertAdjacentHTML("beforeend", buildPlaylistMenuHtml("getCurrentWatchVideoObj()", "watch-pl-btn"));
    }

    function getCurrentWatchVideoObj() {
      const d = currentWatch.details;
      return {
        id: d.id,
        title: d.title,
        channel_id: d.channel_id,
        channel_name: d.channel_name,
        source: "you_tube",
        duration_secs: null,
        view_count: d.view_count,
        published_at: null,
        thumbnail_url: `https://i.ytimg.com/vi/${d.id}/hqdefault.jpg`,
        is_short: false
      };
    }

    async function addVideoObjToPlaylist(playlistId, video, triggerId) {
      if (!video) return;
      await invoke("add_to_playlist", { playlistId, video });
      await loadPlaylists();
      closeAllPlaylistMenus();
      const btn = document.getElementById(triggerId);
      if (btn) {
        const orig = btn.textContent;
        btn.textContent = "Saved ✓";
        setTimeout(() => { btn.textContent = orig; }, 1200);
      }
    }

    async function createAndAddPlaylist(inputEl, video, triggerId) {
      const name = inputEl.value.trim();
      if (!name) return;
      const created = await invoke("create_playlist", { name });
      await addVideoObjToPlaylist(created.id, video, triggerId);
    }

    async function movePlaylistItem(playlistId, playlistName, videoId, direction) {
      await invoke("move_playlist_item", { playlistId, videoId, direction });
      openPlaylist(playlistId, playlistName);
    }

    async function removePlaylistItem(playlistId, playlistName, videoId) {
      await invoke("remove_from_playlist", { playlistId, videoId });
      await loadPlaylists();
      openPlaylist(playlistId, playlistName);
    }

    async function runBackupExport() {
      const msg = document.getElementById("backupMsg");
      try {
        const path = await invoke("export_backup");
        msg.textContent = `Exported to ${path}`;
      } catch (e) {
        msg.textContent = `Export failed: ${e}`;
      }
    }

    async function removeCustomPlaylist(playlistId) {
      await invoke("delete_playlist", { playlistId });
      await loadPlaylists();
      showTrending();
    }

    let filteredVideosCache = [];

    function renderVideoGrid(title, videos, extraHtml = "", playlistContext = null) {
      currentVideos = videos;
      filteredVideosCache = filterShorts(videos);
      const main = document.getElementById("mainView");
      main.innerHTML = `
        ${extraHtml.includes("showTrending(true)")
          ? `<div class="feed-head"><h2 class="section-title" style="margin:0;text-transform:none;font-size:15px;">Home Feed</h2><button onclick="showTrending(true)">↻ Refresh Feed</button></div>`
          : `${extraHtml}<h2 class="section-title">${title} (${filteredVideosCache.length})</h2>`}
        <div class="grid">
          ${filteredVideosCache.map((v, idx) => {
            const prog = progressMap[v.id];
            const pct = prog && prog[1] > 0 ? Math.min(100, Math.round((prog[0] / prog[1]) * 100)) : 0;
            return `
            <div class="card" onclick="watchVideo(${jsArg(v.id)})">
              <div class="thumb-wrap">
                <img src="${fixImgUrl(v.thumbnail_url) || `https://i.ytimg.com/vi/${v.id}/hqdefault.jpg`}" referrerpolicy="no-referrer" loading="lazy" />
                <div class="pl-actions">
                  ${playlistContext
                    ? `<div style="display:flex;gap:3px;">
                        <button class="wl-btn" title="Move Up" onclick="event.stopPropagation(); movePlaylistItem(${jsArg(playlistContext.id)}, '${playlistContext.name.replace(/'/g, "\\'")}', '${v.id}', -1)">↑</button>
                        <button class="wl-btn" title="Move Down" onclick="event.stopPropagation(); movePlaylistItem(${jsArg(playlistContext.id)}, '${playlistContext.name.replace(/'/g, "\\'")}', '${v.id}', 1)">↓</button>
                        <button class="wl-btn" title="Remove" onclick="event.stopPropagation(); removePlaylistItem(${jsArg(playlistContext.id)}, '${playlistContext.name.replace(/'/g, "\\'")}', '${v.id}')">✕</button>
                       </div>`
                    : `<button class="wl-btn" onclick="event.stopPropagation(); openCardPlaylistMenu(${idx}, this)">Add to playlist</button>`}
                </div>
                ${v.duration_secs ? `<span class="badge">${fmtDur(v.duration_secs)}</span>` : ""}
                ${pct > 0 ? `<div class="prog-bar" style="width:${pct}%;"></div>` : ""}
              </div>
              <div class="card-body">
                <div class="card-title">${esc(v.title)}</div>
                <div class="card-meta">
                  <span onclick="event.stopPropagation(); openChannel(${jsArg(v.channel_id)})">${esc(v.channel_name)}</span>
                  ${v.view_count ? ` • ${fmtViews(v.view_count)}` : ""}
                </div>
              </div>
            </div>
          `}).join("")}
        </div>
      `;
    }

    async function openPlaylist(playlistId, playlistName) {
      setActiveNav(`nav-pl-${playlistId}`);
      const videos = await invoke("get_playlist_videos", { playlistId });
      const isCore = ["study", "music", "watch-queue"].includes(playlistId);
      const headerHtml = `
        <div style="margin-bottom:14px;display:flex;gap:10px;align-items:center;">
          ${videos.length ? `<button onclick="startPlaylistQueue(${jsArg(playlistId)})">▶ Play All (${videos.length})</button>` : ""}
          ${!isCore ? `<button onclick="removeCustomPlaylist(${jsArg(playlistId)})">Delete Playlist</button>` : ""}
        </div>
      `;
      renderVideoGrid(playlistName, videos, headerHtml, { id: playlistId, name: playlistName });
    }

    async function startPlaylistQueue(playlistId) {
      const videos = await invoke("get_playlist_videos", { playlistId });
      if (!videos.length) return;
      activeQueue = videos;
      activeQueueIndex = 0;
      watchVideo(activeQueue[0].id, true);
    }

    async function playNextInQueue() {
      if (activeQueue.length > 0 && activeQueueIndex + 1 < activeQueue.length) {
        activeQueueIndex += 1;
        watchVideo(activeQueue[activeQueueIndex].id, true);
      }
    }

    async function showDownloads() {
      setActiveNav("nav-downloads");
      const files = await invoke("list_downloads");
      const main = document.getElementById("mainView");
      main.innerHTML = `
        <h2 class="section-title">Offline Downloads (${files.length})</h2>
        <div class="grid">
          ${files.map((f, idx) => `
            <div class="card" onclick="playOfflineDownload(${idx})">
              <div class="thumb-wrap">
                <img src="${f.video_id ? `https://i.ytimg.com/vi/${f.video_id}/hqdefault.jpg` : ""}" referrerpolicy="no-referrer" />
                <div class="pl-actions">
                  <button class="wl-btn" onclick="event.stopPropagation(); removeDownloadedFile('${f.file_path.replace(/'/g, "\\'")}')">✕ Delete</button>
                </div>
                <span class="badge">${f.is_audio ? "OPUS" : "MKV"} • ${f.size_mb.toFixed(1)} MB</span>
              </div>
              <div class="card-body">
                <div class="card-title">${esc(f.title)}</div>
                <div class="card-meta">${f.is_audio ? "Offline Audio" : "Offline Video"}</div>
              </div>
            </div>
          `).join("")}
        </div>
      `;
      window._offlineDownloads = files;
    }

    function playOfflineDownload(idx) {
      const item = window._offlineDownloads?.[idx];
      if (!item) return;
      const assetUrl = convertFileSrc(item.file_path);
      const host = document.getElementById("persistentPlayerHost");
      document.body.appendChild(host);
      host.style.display = "flex";
      host.className = "mini-mode";
      host.innerHTML = `
        <div class="player-shell">
          <video id="vidEl" controls autoplay src="${assetUrl}"></video>
          <audio id="audEl"></audio>
          <div class="player-controls">
            <span style="font-weight:700;color:var(--warm-latte);">${item.title} (Offline)</span>
            <button onclick="closeMiniPlayer()">✕</button>
          </div>
        </div>
      `;
    }

    async function removeDownloadedFile(filePath) {
      await invoke("delete_download", { filePath });
      showDownloads();
    }

    async function showTrending(forceRefresh = false) {
      setActiveNav("nav-trending");
      refreshProgressMap();
      const main = document.getElementById("mainView");
      if (!currentVideos.length || forceRefresh) {
        main.innerHTML = `<div class="section-title">Loading Home Feed...</div>`;
      }
      let subItems = [];
      let expItems = [];
      const mergeAndPaint = () => {
        const seen = new Set();
        const combined = [...subItems.slice(0, 8), ...expItems].filter(v => {
          if (seen.has(v.id)) return false;
          seen.add(v.id);
          return true;
        });
        if (combined.length) {
          const refreshBtn = `<div style="margin-bottom:12px;display:flex;justify-content:flex-end;"><button onclick="showTrending(true)">↻ Refresh Feed</button></div>`;
          renderVideoGrid("Home Feed", combined, refreshBtn);
        }
      };

      const pExp = invoke("get_trending", { force: forceRefresh })
        .then(items => { expItems = items || []; mergeAndPaint(); })
        .catch(() => {});
      const pSub = invoke("fetch_feed", { force: forceRefresh })
        .then(items => { subItems = items || []; mergeAndPaint(); })
        .catch(() => {});

      await Promise.all([pExp, pSub]);
    }

    async function showFeed() {
      setActiveNav("nav-feed");
      await refreshProgressMap();
      document.getElementById("mainView").innerHTML = `<div class="section-title">Fetching Subscription Feeds...</div>`;
      const videos = await invoke("fetch_feed");
      renderVideoGrid("Subscriptions Feed", videos);
    }

    async function showHistory() {
      setActiveNav("nav-history");
      await refreshProgressMap();
      const videos = await invoke("search_history", { query: "" });
      const headerHtml = videos.length ? `
        <div style="margin-bottom:14px;">
          <button onclick="wipeHistory()">Clear Watch History</button>
        </div>
      ` : "";
      renderVideoGrid("Watch History", videos, headerHtml);
    }

    async function wipeHistory() {
      await invoke("clear_history");
      progressMap = {};
      showHistory();
    }

    function showSettings() {
      setActiveNav("nav-settings");
      document.getElementById("mainView").innerHTML = `
        <div class="settings-grid">
          <h2 class="section-title">Playback & Distraction Controls</h2>
          <div class="panel-box" style="display:flex;flex-direction:column;gap:12px;">
            <label class="setting-row">
              <span>Hide YouTube Shorts across feeds & search</span>
              <input id="setHideShorts" type="checkbox" ${appSettings.hide_shorts ? "checked" : ""} />
            </label>
            <label class="setting-row">
              <span>Auto-skip SponsorBlock segments</span>
              <input id="setAutoSkip" type="checkbox" ${appSettings.auto_skip_sponsors ? "checked" : ""} />
            </label>
            <label class="setting-row">
              <span>Default max video quality</span>
              <select id="setMaxHeight">
                <option value="2160" ${appSettings.default_max_height === 2160 ? "selected" : ""}>2160p (4K)</option>
                <option value="1440" ${appSettings.default_max_height === 1440 ? "selected" : ""}>1440p</option>
                <option value="1080" ${appSettings.default_max_height === 1080 ? "selected" : ""}>1080p</option>
                <option value="720" ${appSettings.default_max_height === 720 ? "selected" : ""}>720p</option>
              </select>
            </label>
            <label class="setting-row">
              <span>Explore feed topic query</span>
              <input id="setTopics" type="text" style="width:300px;" value="${appSettings.home_topics}" />
            </label>
            <div>
              <button onclick="persistSettings()">Save Settings</button>
              <span id="settingsMsg" style="font-size:11px;color:var(--warm-latte);margin-left:10px;"></span>
            </div>
          </div>

          <h2 class="section-title">End-to-End Encrypted Sync Vault</h2>
          <div class="panel-box" style="display:flex;flex-direction:column;gap:10px;">
            <input id="syncUrl" type="text" placeholder="Sync server URL (e.g. https://sync.example.com)" value="${appSettings.sync_server_url}" />
            <input id="syncVault" type="text" placeholder="Vault ID" value="${appSettings.sync_vault_id}" />
            <input id="syncPass" type="password" placeholder="Encryption Passphrase (never stored on disk)" />
            <div style="display:flex;gap:8px;">
              <button onclick="runSyncPush()">Push Encrypted Snapshot</button>
              <button onclick="runSyncPull()">Pull & Merge</button>
            </div>
            <div id="syncMsg" style="font-size:11px;color:var(--warm-latte);"></div>
          </div>

          <h2 class="section-title">Local Library Backup</h2>
          <div class="panel-box" style="display:flex;align-items:center;gap:12px;">
            <button onclick="runBackupExport()">Export JSON Backup</button>
            <span id="backupMsg" style="font-size:11px;color:var(--warm-latte);"></span>
          </div>

          <h2 class="section-title">Import FreeTube / OpenTubeX .db Subscriptions</h2>
          <div class="panel-box">
            <textarea id="ndjsonInput" rows="5" style="width:100%;" placeholder="Paste newline-delimited JSON lines from subscriptions.db..."></textarea>
            <div style="margin-top:8px;">
              <button onclick="doImport()">Import Subscriptions</button>
            </div>
          </div>
        </div>
      `;
    }

    async function persistSettings() {
      appSettings.hide_shorts = document.getElementById("setHideShorts").checked;
      appSettings.auto_skip_sponsors = document.getElementById("setAutoSkip").checked;
      appSettings.default_max_height = parseInt(document.getElementById("setMaxHeight").value, 10);
      appSettings.home_topics = document.getElementById("setTopics").value;
      appSettings.sync_server_url = document.getElementById("syncUrl").value;
      appSettings.sync_vault_id = document.getElementById("syncVault").value;
      await invoke("save_settings", { settings: appSettings });
      document.getElementById("settingsMsg").textContent = "Saved!";
    }

    async function runSyncPush() {
      await persistSettings();
      const passphrase = document.getElementById("syncPass").value;
      const msg = document.getElementById("syncMsg");
      if (!appSettings.sync_server_url || !appSettings.sync_vault_id || !passphrase) {
        msg.textContent = "Enter server URL, vault ID, and passphrase.";
        return;
      }
      msg.textContent = "Encrypting & pushing...";
      try {
        await invoke("sync_push", {
          serverUrl: appSettings.sync_server_url,
          vaultId: appSettings.sync_vault_id,
          passphrase
        });
        msg.textContent = "Encrypted snapshot pushed successfully.";
      } catch (e) {
        msg.textContent = `Push failed: ${e}`;
      }
    }

    async function runSyncPull() {
      await persistSettings();
      const passphrase = document.getElementById("syncPass").value;
      const msg = document.getElementById("syncMsg");
      if (!appSettings.sync_server_url || !appSettings.sync_vault_id || !passphrase) {
        msg.textContent = "Enter server URL, vault ID, and passphrase.";
        return;
      }
      msg.textContent = "Pulling & decrypting...";
      try {
        const count = await invoke("sync_pull", {
          serverUrl: appSettings.sync_server_url,
          vaultId: appSettings.sync_vault_id,
          passphrase
        });
        await loadSubs();
        msg.textContent = `Merged ${count} subscriptions from encrypted vault.`;
      } catch (e) {
        msg.textContent = `Pull failed: ${e}`;
      }
    }

    async function doImport() {
      const rawNdjson = document.getElementById("ndjsonInput").value;
      const count = await invoke("import_ndjson", { rawNdjson });
      await loadSubs();
      alert(`Imported ${count} channels!`);
      showFeed();
    }

    async function runSearch() {
      hideSuggestions();
      const q = document.getElementById("globalSearch").value.trim();
      if (!q) return;
      if (q.includes("youtube.com/") || q.includes("youtu.be/") || /^[a-zA-Z0-9_-]{11}$/.test(q)) {
        return watchVideo(q);
      }
      setActiveNav("");
      document.getElementById("mainView").innerHTML = `<div class="section-title">Searching "${q}"...</div>`;
      const res = await invoke("search_youtube", { query: q });
      const channelsHtml = res.channels.length ? `
        <h2 class="section-title">Channels</h2>
        <div style="display:flex;gap:12px;flex-wrap:wrap;margin-bottom:20px;">
          ${res.channels.map(c => `
            <div style="background:var(--dark-roast);border:1px solid var(--mocha);padding:10px;border-radius:6px;display:flex;align-items:center;gap:10px;">
              ${avatarHtml(c.avatar_url, c.name, 38)}
              <div>
                <div style="font-size:12px;font-weight:700;cursor:pointer;" onclick="openChannel(${jsArg(c.id)})">${c.name}</div>
                <button style="margin-top:4px;padding:4px 8px;font-size:11px;" onclick="toggleSub(${jsArg(c.id)}, '${c.name.replace(/'/g, "\\'")}', '${fixImgUrl(c.avatar_url)}', false, this)">Subscribe</button>
              </div>
            </div>
          `).join("")}
        </div>
      ` : "";
      renderVideoGrid(`Search Results for "${q}"`, res.videos, channelsHtml);
    }

    async function toggleSub(channelId, name, avatarUrl, currentlySubbed, btn) {
      if (currentlySubbed) {
        await invoke("remove_subscription", { channelId });
        if (btn) btn.textContent = "Subscribe";
      } else {
        await invoke("add_subscription", { channelId, name, avatarUrl: fixImgUrl(avatarUrl) || null });
        if (btn) btn.textContent = "Subscribed ✓";
      }
      await loadSubs();
    }

    async function openChannel(channelId) {
      if (!channelId) return;
      setActiveNav("");
      document.getElementById("mainView").innerHTML = `<div class="section-title">Loading Channel...</div>`;
      const data = await invoke("get_channel_page", { channelId });
      let subbed = data.is_subscribed;
      const headerHtml = `
        <div style="background:var(--dark-roast);border:1px solid var(--mocha);padding:14px;border-radius:6px;margin-bottom:18px;display:flex;align-items:center;justify-content:space-between;">
          <div style="display:flex;align-items:center;gap:12px;">
            ${avatarHtml(data.channel.avatar_url, data.channel.name, 48)}
            <div>
              <div style="font-size:15px;font-weight:700;">${data.channel.name}</div>
              <div style="font-size:11px;color:var(--cortado);">${data.channel.id}</div>
            </div>
          </div>
          <button onclick="toggleSub(${jsArg(data.channel.id)}, '${data.channel.name.replace(/'/g, "\\'")}', '${fixImgUrl(data.channel.avatar_url)}', ${subbed}, this).then(() => openChannel('${data.channel.id}'))">
            ${subbed ? "Unsubscribe" : "Subscribe"}
          </button>
        </div>
      `;
      renderVideoGrid("Uploads", data.videos, headerHtml);
    }

    function seekTo(secs) {
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      if (vid) vid.currentTime = secs;
      if (aud) aud.currentTime = secs;
    }

    async function triggerDownload(videoId, audioOnly) {
      const statusEl = document.getElementById("dlStatus");
      statusEl.textContent = audioOnly ? "Downloading Opus audio..." : "Downloading MKV video...";
      try {
        const dir = await invoke("download_video", { videoId, audioOnly });
        statusEl.textContent = `Saved to ${dir}`;
      } catch (e) {
        statusEl.textContent = `Download error: ${e}`;
      }
    }

    async function togglePiP() {
      const vid = document.getElementById("vidEl");
      if (!vid) return;
      try {
        if (document.pictureInPictureElement) await document.exitPictureInPicture();
        else await vid.requestPictureInPicture();
      } catch (e) {
        console.warn("PiP unavailable:", e);
      }
    }

    function expandMiniPlayer() {
      if (currentWatch) {
        renderWatchView(currentWatch, true);
      }
    }

    function closeMiniPlayer() {
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      if (vid) { vid.pause(); vid.src = ""; }
      if (aud) { aud.pause(); aud.src = ""; }
      const host = document.getElementById("persistentPlayerHost");
      host.innerHTML = "";
      host.style.display = "none";
      currentWatch = null;
    }

    async function loadTranscriptBox(vttUrl) {
      const box = document.getElementById("transcriptBox");
      if (!box) return;
      box.innerHTML = `<div style="color:var(--cortado);">Loading transcript...</div>`;
      try {
        activeTranscriptCues = await invoke("get_transcript", { vttUrl });
        renderTranscriptCues("");
      } catch (e) {
        box.innerHTML = `<div style="color:var(--cortado);">Transcript unavailable.</div>`;
      }
    }

    function renderTranscriptCues(filterText) {
      const box = document.getElementById("transcriptBox");
      if (!box) return;
      const q = filterText.trim().toLowerCase();
      const list = q ? activeTranscriptCues.filter(c => c.text.toLowerCase().includes(q)) : activeTranscriptCues;
      box.innerHTML = `
        <input type="text" placeholder="Search inside transcript..." value="${filterText}" oninput="renderTranscriptCues(this.value)" style="width:100%;" />
        <div class="transcript-list">
          ${list.map(c => `
            <div class="cue-row" onclick="seekTo(${c.start_secs})">
              <span class="cue-ts">${c.label}</span>
              <span>${esc(c.text)}</span>
            </div>
          `).join("")}
        </div>
      `;
    }

    async function watchVideo(target, keepQueue = false) {
      if (!keepQueue) {
        activeQueue = [];
        activeQueueIndex = -1;
      }
      document.querySelectorAll(".nav-btn").forEach(b => b.classList.remove("active"));
      const main = document.getElementById("mainView");
      main.innerHTML = `<div class="section-title">Loading Video, Captions, DeArrow & SponsorBlock...</div>`;

      const payload = await invoke("open_watch", { target });
      currentWatch = payload;
      activeSegments = payload.segments;
      lastSavedProgress = payload.resume_secs || 0;
      renderWatchView(payload, false);
    }

    function renderWatchView(payload, reuseExistingMedia) {
      const d = payload.details;
      const main = document.getElementById("mainView");
      const host = document.getElementById("persistentPlayerHost");

      const idx720 = d.video_streams.findIndex(s => s.quality === "720p"); const defaultVideo = (idx720 !== -1 ? d.video_streams[idx720] : d.video_streams[0]) || d.muxed_streams[0];
      const defaultAudio = d.audio_streams[0];

      main.innerHTML = `
        <div class="watch-layout">
          <div>
            <div id="watchPlayerSlot"></div>

            <h1 style="font-size:16px;margin:14px 0 8px 0;">${esc(d.title)}</h1>
            <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:12px;flex-wrap:wrap;gap:10px;">
              <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
                ${avatarHtml(d.channel_avatar, d.channel_name, 34)}
                <strong style="cursor:pointer;color:var(--warm-latte);" onclick="openChannel(${jsArg(d.channel_id)})">${esc(d.channel_name)}</strong>
                <button style="margin:0;height:30px;display:inline-flex;align-items:center;" onclick="toggleSub(${jsArg(d.channel_id)}, '${d.channel_name.replace(/'/g, "\\'")}', '${fixImgUrl(d.channel_avatar)}', ${payload.is_subscribed}, this)">
                  ${payload.is_subscribed ? "Subscribed ✓" : "Subscribe"}
                </button>
                <span style="position:relative;display:inline-flex;align-items:center;">
                  <button style="margin:0;height:30px;display:inline-flex;align-items:center;" onclick="event.stopPropagation(); openWatchPlaylistMenu(this)">+ Playlist</button>
                </span>
                ${d.subtitles.length ? `<button onclick="loadTranscriptBox(${jsArg(d.subtitles[0].url)})">Transcript</button>` : ""}
              </div>
              <div id="watchStats" style="font-size:12px;color:var(--cortado);">
                ${fmtViews(d.view_count)}
                <span id="rydBadge">${payload.votes ? ` • 👍 ${payload.votes.likes} • 👎 ${payload.votes.dislikes}` : ""}</span>
                ${activeSegments.length ? ` • SponsorBlock: ${activeSegments.length}` : ""}
              </div>
            </div>

            <div id="transcriptBox" class="panel-box" style="display:none;"></div>

            ${d.chapters.length ? `
              <div class="panel-box">
                <div class="section-title" style="font-size:11px;margin-bottom:6px;">Chapters</div>
                ${d.chapters.map(ch => `<span class="chapter-chip" onclick="seekTo(${ch.start_secs})"><strong>${esc(ch.label)}</strong> ${esc(ch.title)}</span>`).join("")}
              </div>
            ` : ""}

            <div class="panel-box desc-box">${esc(d.description || "No description.")}</div>

            <div id="commentsPanel" class="panel-box" style="margin-top:12px;">
              <div class="section-title" style="font-size:11px;margin-bottom:8px;">Top Comments (${d.comments.length || "..."})</div>
              ${d.comments.length ? d.comments.map(c => `
                <div class="comment-item">
                  <div style="font-size:11px;color:var(--warm-latte);margin-bottom:4px;"><strong>${esc(c.author)}</strong> • ${esc(c.published)} • 👍 ${Number(c.likes) || 0}</div>
                  <div style="font-size:12px;white-space:pre-wrap;">${esc(c.text)}</div>
                </div>
              `).join("") : `<div style="color:var(--cortado);font-size:12px;">Loading comments...</div>`}
            </div>
          </div>

          <div>
            ${activeQueue.length ? `
              <h2 class="section-title">Active Playlist Queue (${activeQueueIndex + 1}/${activeQueue.length})</h2>
              <div style="display:flex;flex-direction:column;gap:8px;margin-bottom:18px;">
                ${activeQueue.map((qItem, qi) => `
                  <div class="card" style="flex-direction:row;border-color:${qi === activeQueueIndex ? 'var(--cortado)' : 'var(--mocha)'};" onclick="activeQueueIndex=${qi}; watchVideo(${jsArg(qItem.id)}, true)">
                    <div class="card-body" style="padding:6px 8px;">
                      <div class="card-title" style="font-size:11px;">${qi === activeQueueIndex ? '▶ ' : ''}${esc(qItem.title)}</div>
                      <div class="card-meta" style="font-size:10px;">${qItem.channel_name}</div>
                    </div>
                  </div>
                `).join("")}
              </div>
            ` : ""}

            <h2 class="section-title">Up Next</h2>
            <div style="display:flex;flex-direction:column;gap:10px;">
              ${filterShorts(d.related_videos).slice(0, 15).map(r => `
                <div class="card" style="flex-direction:row;" onclick="watchVideo(${jsArg(r.id)})">
                  <img src="${fixImgUrl(r.thumbnail_url) || `https://i.ytimg.com/vi/${r.id}/hqdefault.jpg`}" referrerpolicy="no-referrer" style="width:130px;height:76px;object-fit:cover;" />
                  <div class="card-body" style="padding:6px 8px;">
                    <div class="card-title" style="font-size:11px;">${r.title}</div>
                    <div class="card-meta" style="font-size:10px;">${r.channel_name}</div>
                  </div>
                </div>
              `).join("")}
            </div>
          </div>
        </div>
      `;

      const slot = document.getElementById("watchPlayerSlot");
      slot.appendChild(host);
      host.style.display = "block";
      host.className = "docked-watch";

      if (reuseExistingMedia) {
        const miniTitle = document.getElementById("miniTitle");
        if (miniTitle) miniTitle.style.display = "none";
        return;
      }

      host.innerHTML = `
        <div class="player-shell">
          <div id="sbToast" class="sb-toast"></div>
          <video id="vidEl" controls autoplay preload="metadata" playsinline crossorigin="anonymous" src="${defaultVideo ? defaultVideo.url : ""}">
            ${d.subtitles.map(sub => `<track kind="subtitles" srclang="${esc(sub.lang)}" label="${esc(sub.label)}" src="${esc(sub.url)}" />`).join("")}
          </video>
          <audio id="audEl" preload="metadata" src="${defaultAudio ? defaultAudio.url : ""}"></audio>
          <div class="player-controls" style="display:flex;flex-direction:column;gap:8px;padding:10px 12px;">
            <div style="display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:10px;">
              <div style="display:flex;align-items:center;gap:8px;">
                <span id="miniTitle" style="display:none;max-width:220px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:700;color:var(--warm-latte);cursor:pointer;" onclick="expandMiniPlayer()">${esc(d.title)}</span>
                <button title="Rewind 10s" onclick="nudgePlayback(-10)">⏪</button>
                <button id="playPauseBtn" title="Play / Pause" onclick="togglePlayPause()">⏯</button>
                <button title="Forward 10s" onclick="nudgePlayback(10)">⏩</button>
                <span id="timeReadout" style="color:var(--cortado);font-size:11px;margin-left:4px;">0:00</span>
              </div>
              <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
                <label style="display:inline-flex;align-items:center;gap:5px;">Quality
                  <select id="qualitySel" onchange="switchQuality()">
                    ${d.video_streams.map((s, i) => `<option value="v:${i}" ${(idx720 !== -1 ? i === idx720 : i === 0) ? "selected" : ""}>${s.quality}</option>`).join("")}
                    ${d.muxed_streams.map((s, i) => `<option value="m:${i}">${s.quality} (Muxed)</option>`).join("")}
                    ${(!d.muxed_streams.length && !d.video_streams.length) ? `<option value="">No playable streams - extractor failed (run saga from a terminal to see why)</option>` : ""}
                  </select>
                </label>
                <label style="display:inline-flex;align-items:center;gap:5px;">Speed
                  <select onchange="setSpeed(this.value)">
                    <option value="0.75">0.75x</option>
                    <option value="1" selected>1.0x</option>
                    <option value="1.25">1.25x</option>
                    <option value="1.5">1.5x</option>
                    <option value="2">2.0x</option>
                  </select>
                </label>
                ${d.subtitles.length ? `
                  <label style="display:inline-flex;align-items:center;gap:5px;">CC
                    <select onchange="setCaptionTrack(this.value)">
                      <option value="-1">Off</option>
                      ${d.subtitles.map((sub, si) => `<option value="${si}">${esc(sub.label)}</option>`).join("")}
                    </select>
                  </label>
                ` : ""}
              </div>
            </div>
            <div style="display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:8px;padding-top:6px;border-top:1px solid var(--mocha);">
              <div style="display:flex;align-items:center;gap:8px;">
                <label style="display:inline-flex;align-items:center;gap:5px;cursor:pointer;"><input id="audioOnlyChk" type="checkbox" onchange="toggleAudioOnly()" /> Audio only</label>
                <button onclick="togglePiP()">PiP</button>
                <button onclick="invoke('popout_mpv', { videoId: ${jsArg(d.id)}, maxHeight: ${appSettings.default_max_height}, audioOnly: false })">mpv</button>
              </div>
              <div style="display:flex;align-items:center;gap:6px;">
                <button onclick="triggerDownload(${jsArg(d.id)}, false)">↓ Video</button>
                <button onclick="triggerDownload(${jsArg(d.id)}, true)">↓ Audio</button>
                ${activeQueue.length > 0 ? `<button onclick="playNextInQueue()">Next ⏭</button>` : ""}
                <button title="Close Mini-Player" onclick="closeMiniPlayer()">✕</button>
                <span id="dlStatus" style="color:var(--warm-latte);font-size:11px;"></span>
              </div>
            </div>
          </div>
        </div>
      `;

      wireSyncPlayer(d.id, d.video_streams.length > 0, payload.resume_secs || 0);
      invoke("get_votes", { videoId: d.id }).then(v => {
        const badge = document.getElementById("rydBadge");
        if (badge && v) badge.textContent = ` • 👍 ${v.likes} • 👎 ${v.dislikes}`;
      }).catch(() => {});

      invoke("get_comments", { videoId: d.id }).then(list => {
        const panel = document.getElementById("commentsPanel");
        if (!panel || !Array.isArray(list)) return;
        panel.innerHTML = `<div class="section-title" style="font-size:11px;margin-bottom:8px;">Top Comments (${list.length})</div>` +
          (list.length ? list.map(c => `
            <div class="comment-item">
              <div style="font-size:11px;color:var(--warm-latte);margin-bottom:4px;"><strong>${esc(c.author)}</strong> • ${esc(c.published)} • 👍 ${Number(c.likes) || 0}</div>
              <div style="font-size:12px;white-space:pre-wrap;">${esc(c.text)}</div>
            </div>
          `).join("") : `<div style="color:var(--cortado);font-size:12px;">No comments loaded.</div>`);
      }).catch(() => {});
    }

    const _origLoadTranscript = loadTranscriptBox;
    loadTranscriptBox = async function(vttUrl) {
      const box = document.getElementById("transcriptBox");
      if (box) box.style.display = "block";
      return _origLoadTranscript(vttUrl);
    };

    function setCaptionTrack(idxStr) {
      const vid = document.getElementById("vidEl");
      if (!vid || !vid.textTracks) return;
      const targetIdx = parseInt(idxStr, 10);
      for (let i = 0; i < vid.textTracks.length; i++) {
        vid.textTracks[i].mode = (i === targetIdx) ? "showing" : "disabled";
      }
    }

    function wireSyncPlayer(videoId, useSeparateAudio, resumeSecs) {
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      const toast = document.getElementById("sbToast");
      if (!vid || !aud) return;

      if (resumeSecs > 5) {
        vid.addEventListener("loadedmetadata", () => {
          if (vid.duration && resumeSecs < vid.duration - 10) {
            vid.currentTime = resumeSecs;
            if (useSeparateAudio) aud.currentTime = resumeSecs;
          }
        }, { once: true });
      }

      if (useSeparateAudio) {
        vid.muted = true;
        vid.addEventListener("play", () => { aud.currentTime = vid.currentTime; aud.play(); });
        vid.addEventListener("pause", () => aud.pause());
        vid.addEventListener("seeking", () => { aud.currentTime = vid.currentTime; });
        vid.addEventListener("ratechange", () => { aud.playbackRate = vid.playbackRate; });
      }

      vid.addEventListener("ended", () => {
        invoke("save_progress", { videoId, progressSecs: 0, durationSecs: Math.floor(vid.duration || 0) || null });
        if (activeQueue.length > 0 && activeQueueIndex + 1 < activeQueue.length) {
          playNextInQueue();
        }
      });

      vid.addEventListener("timeupdate", () => {
        if (useSeparateAudio && !vid.paused && Math.abs(vid.currentTime - aud.currentTime) > 0.25) {
          aud.currentTime = vid.currentTime;
        }
        const t = vid.currentTime;
        if (Math.abs(t - lastSavedProgress) >= 5) {
          lastSavedProgress = t;
          invoke("save_progress", {
            videoId,
            progressSecs: Math.floor(t),
            durationSecs: Number.isFinite(vid.duration) ? Math.floor(vid.duration) : null
          });
        }
        if (!appSettings.auto_skip_sponsors) return;
        for (const seg of activeSegments) {
          if (t >= seg.start_secs && t < seg.end_secs - 0.3) {
            vid.currentTime = seg.end_secs;
            if (useSeparateAudio) aud.currentTime = seg.end_secs;
            toast.textContent = `Skipped ${seg.category}`;
            toast.style.display = "block";
            setTimeout(() => { toast.style.display = "none"; }, 2500);
            break;
          }
        }
      });
          vid.addEventListener("volumechange", () => {
        if (aud) {
          aud.muted = vid.muted;
          aud.volume = vid.volume;
        }
      });
      if (aud) {
        aud.muted = vid.muted;
        aud.volume = vid.volume;
      }
    }
    function switchQuality() {
      if (!currentWatch) return;
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      const val = document.getElementById("qualitySel").value;
      const t = vid.currentTime;
      const [kind, idxStr] = val.split(":");
      const idx = parseInt(idxStr, 10);

      if (kind === "v") {
        vid.src = currentWatch.details.video_streams[idx].url;
        vid.muted = true;
        vid.currentTime = t;
        aud.currentTime = t;
        vid.play();
      } else {
        aud.pause();
        vid.src = currentWatch.details.muxed_streams[idx].url;
        vid.muted = false;
        vid.currentTime = t;
        vid.play();
      }
    }

    function toggleAudioOnly() {
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      const audioOnly = document.getElementById("audioOnlyChk").checked;
      vid.style.display = audioOnly ? "none" : "block";
      if (audioOnly && aud.src) {
        vid.pause();
        aud.play();
      }
    }

    function setSpeed(rate) {
      const r = parseFloat(rate);
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      if (vid) vid.playbackRate = r;
      if (aud) aud.playbackRate = r;
    }

    function togglePlayPause() {
      const vid = document.getElementById("vidEl");
      if (!vid) return;
      vid.paused ? vid.play() : vid.pause();
    }

    function nudgePlayback(delta) {
      const vid = document.getElementById("vidEl");
      const aud = document.getElementById("audEl");
      if (!vid) return;
      vid.currentTime = Math.max(0, vid.currentTime + delta);
      if (aud) aud.currentTime = vid.currentTime;
    }

    setInterval(() => {
      const vid = document.getElementById("vidEl");
      const el = document.getElementById("timeReadout");
      if (!vid || !el) return;
      const cur = fmtDur(Math.floor(vid.currentTime || 0)) || "0:00";
      const tot = Number.isFinite(vid.duration) ? fmtDur(Math.floor(vid.duration)) : "";
      el.textContent = tot ? `${cur} / ${tot}` : cur;
    }, 500);

    loadSettings()
      .then(loadPlaylists)
      .then(loadSubs)
      .then(async () => {
        const startup = await invoke("get_startup_target").catch(() => null);
        if (startup) {
          await watchVideo(startup);
        } else {
          await showTrending();
        }
      });
  