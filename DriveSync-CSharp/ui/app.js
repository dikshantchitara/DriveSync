(function () {
  var currentTab = "dashboard";
  var activityTab = "history";
  var activityQuery = "";
  var driveQuery = "";
  var logFilter = "all";
  var logSearch = "";
  var lastLogId = 0;
  var clearedBeforeLogId = 0;
  var lastVisibleLogs = [];
  var logRows = [];
  var latestState = null;
  var dirty = { excludes: false, settings: false, auth: false, mount: false };
  var foldersSignature = "";
  var overviewFoldersSig = "";
  var accountsSignature = "";
  var historySignature = "";
  var uploadSignature = "";
  var skipSignature = "";
  var themeApplied = false;
  var lastReviewAction = "";
  var reviewItems = [];
  var reviewSeenAt = "";
  var dismissed = {};
  var selected = {};
  var reviewQuery = "";
  var reviewBlocked = "";
  var reviewPaintSig = "";
  var reviewPending = false;
  var reviewLoading = false;
  var transferRows = {};
  var confirmResolver = null;
  var OLD_BUILD = "That action is not available from this page yet. Reload DriveSync and try again.";

  function $(id) { return document.getElementById(id); }

  function fmtBytes(bytes) {
    if (!bytes || bytes <= 0) return "0 B";
    var units = ["B", "KB", "MB", "GB", "TB"];
    var i = Math.floor(Math.log(bytes) / Math.log(1024));
    if (i >= units.length) i = units.length - 1;
    return (bytes / Math.pow(1024, i)).toFixed(i === 0 ? 0 : 2) + " " + units[i];
  }

  function fmtBytesSI(bytes) {
    if (!bytes || bytes <= 0) return "0 B";
    var units = ["B", "KB", "MB", "GB", "TB"];
    var i = Math.floor(Math.log(bytes) / Math.log(1000));
    if (i >= units.length) i = units.length - 1;
    return (bytes / Math.pow(1000, i)).toFixed(i === 0 ? 0 : 1) + " " + units[i];
  }

  function flashButton(btn, label) {
    if (!btn) return;
    var orig = btn.getAttribute("data-orig") || btn.textContent;
    btn.setAttribute("data-orig", orig);
    btn.textContent = label;
    btn.classList.add("is-feedback");
    setTimeout(function () {
      btn.textContent = orig;
      btn.classList.remove("is-feedback");
    }, 1400);
  }

  function fmtEta(sec) {
    if (sec === null || sec === undefined || sec < 0 || !isFinite(sec)) return "Calculating";
    if (sec < 60) return Math.round(sec) + "s";
    var m = Math.floor(sec / 60);
    var s = Math.round(sec % 60);
    if (m < 60) return m + "m " + s + "s";
    var h = Math.floor(m / 60);
    return h + "h " + (m % 60) + "m";
  }

  function esc(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function setText(id, text, calm) {
    var el = $(id);
    if (!el) return;
    if (el.textContent !== text) {
      el.textContent = text;
      if (calm) return;
      el.classList.remove("is-tick");
      void el.offsetWidth;
      el.classList.add("is-tick");
    }
  }

  function compareLabel(mode) {
    var m = String(mode || "modtime").toLowerCase();
    if (m === "checksum" || m === "md5" || m === "size+md5") return "Size + MD5 checksum";
    if (m === "size" || m === "size-only") return "Size only";
    return "Size + modified time";
  }

  function compareHintText(mode) {
    var m = String(mode || "modtime").toLowerCase();
    if (m === "checksum" || m === "md5" || m === "size+md5") {
      return "Compares size and MD5 content hash. Any single-byte code edit is uploaded even if file size and timestamp stay the same.";
    }
    if (m === "size" || m === "size-only") {
      return "Fastest metadata scan, but skips files when byte length matches. Same-size code edits will not upload in this mode.";
    }
    return "Checks size and modified timestamp (with MD5 verify if times differ). Any saved code edit uploads again, even if the byte length did not change.";
  }

  function updateCompareHint() {
    var sel = $("selCompare");
    var hint = $("compareHint");
    if (!sel || !hint) return;
    hint.textContent = compareHintText(sel.value);
  }

  function notify(title, detail, kind) {
    var host = $("toasts");
    if (!host) return;
    var el = document.createElement("div");
    el.className = "toast" + (kind ? " toast--" + kind : "");
    var strong = document.createElement("strong");
    strong.textContent = title;
    var span = document.createElement("span");
    span.textContent = detail || "";
    el.appendChild(strong);
    el.appendChild(span);
    host.appendChild(el);
    while (host.children.length > 4) host.removeChild(host.firstChild);
    setTimeout(function () {
      if (el.parentNode) el.parentNode.removeChild(el);
    }, 6500);
  }

  function api(method, url, body) {
    return fetch(url, {
      method: method,
      headers: body ? { "Content-Type": "application/json" } : {},
      body: body ? JSON.stringify(body) : undefined
    }).then(function (r) {
      return r.text().then(function (text) {
        var data;
        try { data = text ? JSON.parse(text) : {}; }
        catch (e) {
          var err = new Error("DriveSync answered with HTTP " + r.status + " and no usable message.");
          err.status = r.status;
          throw err;
        }
        if (!data || typeof data !== "object") data = {};
        data._status = r.status;
        if (method !== "GET" && (r.status >= 400 || data.ok === false)) {
          notify("That did not finish", data.error || ("DriveSync returned " + r.status + "."), "bad");
        }
        return data;
      });
    }).catch(function (err) {
      if (method !== "GET") notify("That did not finish", (err && err.message) ? err.message : "DriveSync did not answer.", "bad");
      throw err;
    });
  }

  function effectiveChunk(transfers, requested) {
    var req = Math.max(32, Math.min(256, requested || 128));
    var chunk = 32;
    while (chunk * 2 <= req) chunk *= 2;
    var t = Math.max(1, transfers || 1);
    while (t * chunk > 2048 && chunk > 32) chunk /= 2;
    return chunk;
  }

  function switchTab(tab) {
    if (!tab) tab = "dashboard";
    currentTab = tab;
    document.querySelectorAll("[data-tab]").forEach(function (btn) {
      var on = btn.getAttribute("data-tab") === tab;
      btn.setAttribute("aria-selected", on ? "true" : "false");
    });
    document.querySelectorAll("[data-panel]").forEach(function (sec) {
      var on = sec.getAttribute("data-panel") === tab;
      sec.hidden = !on;
      sec.classList.remove("view-in");
      if (on) {
        void sec.offsetWidth;
        sec.classList.add("view-in");
      }
    });
    if (location.hash !== "#" + tab) {
      try { history.replaceState(null, "", "#" + tab); } catch (e) {}
    }
    if (tab === "review") renderReviewList();
  }

  function switchActivityTab(mode) {
    activityTab = (mode === "skipped" || mode === "uploaded") ? mode : "history";
    document.querySelectorAll("[data-activity]").forEach(function (btn) {
      btn.setAttribute("aria-selected", btn.getAttribute("data-activity") === activityTab ? "true" : "false");
    });
    if ($("actHistoryPane")) $("actHistoryPane").hidden = activityTab !== "history";
    if ($("actUploadedPane")) $("actUploadedPane").hidden = activityTab !== "uploaded";
    if ($("actSkippedPane")) $("actSkippedPane").hidden = activityTab !== "skipped";
  }

  document.querySelectorAll("[data-tab]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      switchTab(btn.getAttribute("data-tab"));
    });
  });

  document.querySelectorAll("[data-activity]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      switchActivityTab(btn.getAttribute("data-activity"));
    });
  });

  if ($("inpActivitySearch")) {
    $("inpActivitySearch").addEventListener("input", function () {
      activityQuery = ($("inpActivitySearch").value || "").trim().toLowerCase();
      if (latestState) renderActivityPanes(latestState);
    });
  }
  if ($("btnRunPending")) {
    $("btnRunPending").addEventListener("click", function () {
      api("POST", "/api/sync/start", { dryRun: false, fresh: false }).then(pollState);
    });
  }
  if ($("overviewFoldersBody")) {
    $("overviewFoldersBody").addEventListener("click", function (ev) {
      var syncBtn = ev.target.closest ? ev.target.closest("[data-ov-sync]") : null;
      if (syncBtn) {
        var lpSync = syncBtn.getAttribute("data-ov-sync") || "";
        if (!lpSync) return;
        flashButton(syncBtn, "Starting");
        api("POST", "/api/folders/sync-one", { localPath: lpSync }).then(pollState);
        return;
      }
      var openBtn = ev.target.closest ? ev.target.closest("[data-ov-open]") : null;
      if (openBtn) {
        var lpOpen = openBtn.getAttribute("data-ov-open") || "";
        if (!lpOpen) return;
        flashButton(openBtn, "Opening");
        api("POST", "/api/folders/open", { localPath: lpOpen });
      }
    });
  }

  if ($("btnManageFolders")) {
    $("btnManageFolders").addEventListener("click", function () { switchTab("folders"); });
  }
  if ($("btnCompareStatus")) {
    $("btnCompareStatus").addEventListener("click", function () {
      switchTab("settings");
      setTimeout(function () {
        if ($("selCompare")) $("selCompare").focus();
      }, 60);
    });
  }

  window.addEventListener("hashchange", function () {
    switchTab((location.hash || "#dashboard").replace("#", ""));
  });

  function updateThemeButton() {
    var mode = document.documentElement.getAttribute("data-mode") || "dark";
    $("btnTheme").textContent = mode === "dark" ? "Light theme" : "Dark theme";
  }

  $("btnTheme").addEventListener("click", function () {
    var cur = document.documentElement.getAttribute("data-mode") || "dark";
    var next = cur === "dark" ? "light" : "dark";
    document.documentElement.setAttribute("data-mode", next);
    try { localStorage.setItem("drivesync_mode", next); } catch (e) {}
    updateThemeButton();
    drawSpark(latestState && latestState.sync ? latestState.sync.speedHistory : []);
    api("POST", "/api/settings/theme", { theme: next }).catch(function () {});
  });
  updateThemeButton();

  function quotaView(q) {
    q = q || {};
    var qTotal = q.total || 0;
    var qUsed = q.used || 0;
    var qOther = q.other || 0;
    var qFree = q.free || 0;
    var qTrash = q.trashed || 0;
    var qTotalUsed = qTotal > 0 && qFree >= 0 ? Math.max(qUsed + qOther, qTotal - qFree) : (qUsed + qOther);
    var qPct = qTotal > 0 ? Math.min(100, Math.round((qTotalUsed / qTotal) * 1000) / 10) : 0;
    return { total: qTotal, used: qUsed, other: qOther, free: qFree, trash: qTrash, totalUsed: qTotalUsed, pct: qPct };
  }

  var paceState = { shown: 0, quiet: false, quietN: 0, moveN: 0, send: 0 };
  function settlePace(sample, sendingNow) {
    sample = sample > 0 ? sample : 0;
    var toward = sample < paceState.shown ? 0.4 : 0.62;
    paceState.shown = paceState.shown + (sample - paceState.shown) * toward;
    if (paceState.shown < 64 && sample < 64) paceState.shown = 0;
    var moving = sendingNow > 0;
    if (moving) {
      paceState.quietN = 0;
      paceState.moveN++;
    } else {
      paceState.moveN = 0;
      paceState.quietN++;
    }
    if (!paceState.quiet && paceState.quietN >= 2) paceState.quiet = true;
    if (paceState.quiet && paceState.moveN >= 2) paceState.quiet = false;
    if (sendingNow > 0) paceState.send = sendingNow;
    else if (paceState.quiet) paceState.send = 0;
    return paceState;
  }

  var chartMax = 1;
  function glideSeries(series) {
    var out = [];
    var v = series.length ? Number(series[0]) || 0 : 0;
    for (var i = 0; i < series.length; i++) {
      var target = Number(series[i]) || 0;
      if (target < 0) target = 0;
      v = v + (target - v) * 0.42;
      out.push(v);
    }
    return out;
  }

  function drawSpark(history) {
    var canvas = $("speedCanvas");
    if (!canvas) return;
    var ctx = canvas.getContext("2d");
    var w = canvas.width;
    var h = canvas.height;
    ctx.clearRect(0, 0, w, h);
    var styles = getComputedStyle(document.documentElement);
    var cool = styles.getPropertyValue("--color-cool").trim() || "#6eb6ff";
    var rule = styles.getPropertyValue("--color-rule").trim() || "#333";
    ctx.strokeStyle = rule;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, h - 1);
    ctx.lineTo(w, h - 1);
    ctx.stroke();
    var series = glideSeries(history || []);
    if (!series.length) return;
    var peak = 1;
    series.forEach(function (n) { if (n > peak) peak = n; });
    if (peak > chartMax) chartMax = chartMax + (peak - chartMax) * 0.45;
    else chartMax = Math.max(peak, chartMax * 0.9);
    var max = chartMax > 1 ? chartMax : 1;
    var pts = series.map(function (n, i) {
      return {
        x: series.length === 1 ? w / 2 : (i / (series.length - 1)) * (w - 4) + 2,
        y: h - 4 - ((n / max) * (h - 12))
      };
    });
    ctx.strokeStyle = cool;
    ctx.lineWidth = 2;
    ctx.lineJoin = "round";
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(pts[0].x, pts[0].y);
    for (var i = 1; i < pts.length; i++) {
      var midX = (pts[i - 1].x + pts[i].x) / 2;
      var midY = (pts[i - 1].y + pts[i].y) / 2;
      ctx.quadraticCurveTo(pts[i - 1].x, pts[i - 1].y, midX, midY);
    }
    ctx.lineTo(pts[pts.length - 1].x, pts[pts.length - 1].y);
    ctx.stroke();
  }

  function setCell(el, text) {
    if (el.textContent !== text) el.textContent = text;
  }

  function plainLog(text) {
    var raw = String(text || "");
    var file = raw;
    var mark = raw.indexOf(": Failed to copy:");
    if (mark > 0) file = raw.slice(0, mark);
    var net = /closed network connection|forcibly closed|wsasend|connection reset|broken pipe|i\/o timeout|handshake timeout|network is unreachable/i.test(raw);
    if (net) return file + " — network dropped. This file is tried again.";
    if (raw.indexOf("https://www.googleapis.com") >= 0) return file + " — upload failed and will be tried again.";
    return raw;
  }

  function redropRel(name) {
    var s = String(name || "").trim();
    var em = s.indexOf(" — ");
    if (em > 0) s = s.slice(0, em).trim();
    var fail = s.toLowerCase().indexOf(": failed to copy:");
    if (fail > 0) s = s.slice(0, fail).trim();
    var bar = s.lastIndexOf("|");
    if (bar >= 0) s = s.slice(bar + 1).trim();
    s = s.replace(/\\/g, "/");
    if (/^[A-Za-z]:\//.test(s)) {
      var folders = (latestState && latestState.config && latestState.config.folders) || [];
      var lower = s.toLowerCase();
      var i;
      for (i = 0; i < folders.length; i++) {
        var root = String(folders[i].localPath || "").replace(/\\/g, "/").replace(/\/+$/, "");
        if (!root) continue;
        var rl = root.toLowerCase();
        if (lower.indexOf(rl + "/") === 0) {
          s = s.slice(root.length + 1);
          break;
        }
      }
    }
    s = s.replace(/^\/+/, "");
    if (!s || s.indexOf("..") >= 0 || s.indexOf(":") >= 0) return "";
    return s;
  }

  var dropSig = "";
  var dropSelected = {};
  function renderDropList(serverFailed) {
    var seen = {};
    var items = [];
    function add(name, time) {
      name = String(name || "").trim();
      if (!name || seen[name]) return;
      seen[name] = true;
      items.push({ name: name, time: time || "" });
    }
    (serverFailed || []).forEach(function (n) { add(n, ""); });
    logRows.forEach(function (row) {
      if (row.level !== "error") return;
      var plain = plainLog(row.text);
      if (plain.indexOf("network dropped") < 0 && plain.indexOf("upload failed") < 0) return;
      add(plain.split(" — ")[0], row.time);
    });
    var sig = items.map(function (it) { return it.time + "|" + it.name; }).join("\n");
    if (sig === dropSig) return;
    dropSig = sig;
    items.forEach(function (it) {
      if (!Object.prototype.hasOwnProperty.call(dropSelected, it.name)) dropSelected[it.name] = true;
    });
    if ($("failedBlock")) $("failedBlock").hidden = !items.length;
    $("failedCountMeta").textContent = items.length + (items.length === 1 ? " file" : " files");
    if (!items.length) {
      $("failedList").innerHTML = "<li class=\"empty-state\">No failed files.</li>";
      return;
    }
    $("failedList").innerHTML = items.slice(-40).reverse().map(function (it) {
      var on = dropSelected[it.name] ? " checked" : "";
      var rel = redropRel(it.name);
      return "<li><label class=\"checkbox-row\"><input type=\"checkbox\" data-dropkey=\"" + esc(it.name) + "\" data-redrop=\"" + esc(rel) + "\"" + on + "><span><strong>" + esc(it.time) + "</strong> " + esc(it.name) + "</span></label></li>";
    }).join("");
    if ($("dropNote")) $("dropNote").textContent = items.length + " file" + (items.length === 1 ? "" : "s") + " failed to copy. Select rows to re-upload into the same Drive folder.";
  }

  function workerSlot(tr) {
    var pct = tr && tr.size > 0 ? Math.min(100, Math.round((tr.bytes / tr.size) * 100)) : Math.round((tr && tr.percentage) || 0);
    var finishing = pct >= 99;
    var held = !!(tr && (tr.name || tr.size > 0));
    return { pct: pct, finishing: finishing, sending: held && !finishing };
  }

  function paintActiveTransfers(sync, uploading) {
    var body = $("activeTransfersBody");
    var items = [];
    var sendingN = 0;
    var finishingN = 0;
    (sync.transferring || []).forEach(function (tr) {
      var slot = workerSlot(tr);
      var fpct = slot.pct;
      var sending = slot.sending;
      if (sending) sendingN++;
      var finishing = slot.finishing;
      if (finishing) finishingN++;
      items.push({
        key: "u\n" + (tr.name || ""),
        name: tr.name || "",
        size: fmtBytes(tr.size),
        pct: fpct,
        speed: fmtBytes(tr.speed || 0) + "/s",
        finishing: finishing,
        rawSending: sending,
        state: finishing ? "Finishing" : (sending ? "Sending" : "Waiting"),
        tone: finishing ? "accent" : (sending ? "cool" : "")
      });
    });
    (sync.checking || []).forEach(function (chk) {
      items.push({
        key: "c\n" + chk,
        name: chk,
        size: "",
        pct: null,
        speed: "",
        state: "Checking",
        tone: ""
      });
    });

    var waitingN = Math.max(0, uploading - sendingN - finishingN);
    var meta = items.length
      ? (sendingN + " sending, " + finishingN + " finishing" + (waitingN > 0 ? ", " + waitingN + " waiting" : ""))
      : "0 active";
    if ($("activeCountMeta").textContent !== meta) $("activeCountMeta").textContent = meta;

    if (!items.length) {
      var msg = sync.running
        ? "Comparing files against Drive. Changed files will queue here."
        : "No files are uploading. Start a sync when ready.";
      var emptyCell = body.querySelector("[data-empty]");
      if (!emptyCell || body.children.length !== 1) {
        body.textContent = "";
        var emptyRow = document.createElement("tr");
        var td = document.createElement("td");
        td.colSpan = 5;
        td.className = "empty-state";
        td.setAttribute("data-empty", "1");
        td.textContent = msg;
        emptyRow.appendChild(td);
        body.appendChild(emptyRow);
        transferRows = {};
      } else {
        setCell(emptyCell, msg);
      }
      return;
    }

    if (body.querySelector("[data-empty], .empty-state")) {
      body.textContent = "";
      transferRows = {};
    }

    var seen = {};
    items.forEach(function (it) {
      seen[it.key] = true;
      var row = transferRows[it.key];
      if (!row || row.parentNode !== body) {
        row = document.createElement("tr");
        var nameTd = document.createElement("td");
        var nameEl = document.createElement("span");
        nameEl.className = "file-name";
        nameTd.appendChild(nameEl);
        var sizeTd = document.createElement("td");
        sizeTd.className = "measured";
        var progTd = document.createElement("td");
        progTd.className = "progress-cell";
        var bar = document.createElement("span");
        bar.className = "mini-bar";
        var fill = document.createElement("span");
        bar.appendChild(fill);
        var pctEl = document.createElement("span");
        pctEl.className = "measured";
        progTd.appendChild(bar);
        progTd.appendChild(pctEl);
        var speedTd = document.createElement("td");
        speedTd.className = "measured";
        var stateTd = document.createElement("td");
        var chip = document.createElement("span");
        stateTd.appendChild(chip);
        row.appendChild(nameTd);
        row.appendChild(sizeTd);
        row.appendChild(progTd);
        row.appendChild(speedTd);
        row.appendChild(stateTd);
        body.appendChild(row);
        row._name = nameEl;
        row._size = sizeTd;
        row._fill = fill;
        row._pct = pctEl;
        row._speed = speedTd;
        row._chip = chip;
        row._bar = bar;
        transferRows[it.key] = row;
      }
      if (row._name.textContent !== it.name) {
        row._name.textContent = it.name;
        row._name.title = it.name;
      }
      setCell(row._size, it.size);
      if (it.pct == null) {
        row._bar.hidden = true;
        setCell(row._pct, "Comparing");
      } else {
        row._bar.hidden = false;
        var scale = "scaleX(" + (it.pct / 100) + ")";
        if (row._fill.style.transform !== scale) row._fill.style.transform = scale;
        setCell(row._pct, it.pct + "%");
      }
      setCell(row._speed, it.speed);
      var showSend = !!it.rawSending;
      if (showSend) row._sendHold = 2;
      else if (row._sendHold > 0) {
        row._sendHold--;
        showSend = true;
      }
      var state = it.finishing ? "Finishing" : (it.state === "Checking" ? "Checking" : (showSend ? "Sending" : (it.state || "Waiting")));
      var tone = it.finishing ? "accent" : (showSend ? "cool" : "");
      var chipClass = tone ? ("chip chip--" + tone) : "chip";
      if (row._chip.className !== chipClass) row._chip.className = chipClass;
      setCell(row._chip, state);
    });

    Object.keys(transferRows).forEach(function (key) {
      if (seen[key]) return;
      var stale = transferRows[key];
      if (stale && stale.parentNode) stale.parentNode.removeChild(stale);
      delete transferRows[key];
    });
  }

  function renderUploadLine(entry) {
    var raw = String(entry || "");
    var tag = "New";
    var rest = raw;
    var colon = raw.indexOf(": ");
    if (colon > 0 && colon <= 12) {
      tag = raw.slice(0, colon);
      rest = raw.slice(colon + 2);
    }
    var low = tag.toLowerCase();
    var cls = low === "updated" ? "chip chip--cool" : (low === "pending" ? "chip chip--accent" : "chip chip--ok");
    return "<li><div class=\"upload-row\"><span class=\"" + cls + "\">" + esc(tag) + "</span><span class=\"upload-name\">" + highlight(rest, activityQuery) + "</span></div></li>";
  }

  function renderActivityPanes(s) {
    s = s || {};
    var sync = s.sync || {};
    var q = activityQuery;
    var history = s.history || [];
    var filteredHist = q
      ? history.filter(function (h) {
          var txt = ((h.at || "") + " " + (h.kind || "") + " " + (h.text || "")).toLowerCase();
          return txt.indexOf(q) >= 0;
        })
      : history;
    var nextHistorySig = JSON.stringify({ q: q, rows: filteredHist.slice(0, 15) });
    if (nextHistorySig !== historySignature) {
      historySignature = nextHistorySig;
      $("historyList").innerHTML = filteredHist.length
        ? filteredHist.slice(0, 15).map(function (h) {
            var kind = (h.kind || "run").toLowerCase();
            var chipCls = kind === "completed" ? "chip chip--ok" : (kind === "paused" ? "chip chip--accent" : "chip");
            var label = kind === "completed" ? "Done" : (kind === "paused" ? "Paused" : kind);
            return "<li class=\"activity-row\">" +
              "<span class=\"activity-time\">" + esc(h.at || "") + "</span>" +
              "<span class=\"" + chipCls + "\">" + esc(label) + (h.resumed ? " (resumed)" : "") + "</span>" +
              "<span class=\"activity-text\">" + highlight(h.text || "", q) + "</span>" +
              "</li>";
          }).join("")
        : "<li class=\"empty-state\">" + (q ? "No matching recent runs." : "Finished and paused copies appear here.") + "</li>";
    }

    var uploaded = sync.uploadedFiles || [];
    var uploadedCount = sync.uploadedListed != null ? sync.uploadedListed : uploaded.length;
    if ($("uploadCountMeta")) $("uploadCountMeta").textContent = String(uploadedCount);
    var shownUp = uploaded.slice(-300);
    if (q) shownUp = shownUp.filter(function (n) { return String(n || "").toLowerCase().indexOf(q) >= 0; });
    if ($("btnRunPending")) {
      var hasDryPending = !sync.running && !!sync.dryRun && uploaded.length > 0;
      $("btnRunPending").hidden = !hasDryPending;
    }
    var nextUploadSig = JSON.stringify({ q: q, running: !!sync.running, dry: !!sync.dryRun, count: uploadedCount, tail: shownUp.slice(-80) });
    if ($("uploadList") && nextUploadSig !== uploadSignature) {
      uploadSignature = nextUploadSig;
      if ($("uploadHint")) {
        $("uploadHint").textContent = sync.dryRun
          ? "Dry run preview: these changed or new files will upload on the next real sync."
          : "New files and modified code updates copied during this or the latest run.";
      }
      $("uploadList").innerHTML = shownUp.length
        ? shownUp.slice().reverse().map(renderUploadLine).join("")
        : "<li class=\"empty-state\">" + (q
          ? "No matching uploaded or pending files."
          : (sync.running ? "Watching for new or changed files to upload…" : "Uploaded and dry-run pending files appear here.")) + "</li>";
    }

    var skipped = sync.skipped != null ? sync.skipped : (sync.checks || 0);
    var names = sync.skippedFiles || [];
    var shown = names.slice(-500);
    if (q) shown = shown.filter(function (n) { return String(n || "").toLowerCase().indexOf(q) >= 0; });
    $("skipCountMeta").textContent = String(skipped);
    var checkingNow = (sync.checking || []).filter(Boolean);
    var nextSkipSig = JSON.stringify({
      q: q,
      running: !!sync.running,
      skipped: skipped,
      shown: shown.slice(-80),
      checking: checkingNow.slice(0, 6)
    });
    if (nextSkipSig !== skipSignature) {
      skipSignature = nextSkipSig;
      $("skipList").innerHTML = shown.length
        ? shown.slice().reverse().map(function (n) { return "<li>" + highlight(n, q) + "</li>"; }).join("")
        : "<li class=\"empty-state\">" + (q
          ? "No matching unchanged files."
          : (sync.running
            ? (checkingNow.length
              ? ("Comparing now: " + checkingNow.slice(0, 6).map(function (c) { return esc(c); }).join(", ") + (checkingNow.length > 6 ? "…" : ""))
              : "Comparing files. Matches appear here as Already on Drive.")
            : "Skipped names from the last copy stay here until the next run.")) + "</li>";
      if (!q && sync.running && checkingNow.length && shown.length) {
        $("skipList").insertAdjacentHTML("afterbegin", "<li class=\"empty-state\">Checking now: " + checkingNow.slice(0, 4).map(function (c) { return esc(c); }).join(", ") + "</li>");
      }
      if (!q && names.length && skipped > names.length) {
        $("skipList").insertAdjacentHTML("afterbegin", "<li class=\"empty-state\">Showing the latest " + names.length + " names out of " + skipped + " skipped.</li>");
      }
    }
  }

  function renderState(s) {
    latestState = s;
    var connected = !!s.connected;
    var remoteExists = !!s.remoteExists;
    var sync = s.sync || {};
    var cfg = s.config || {};
    var compareMode = cfg.compare || cfg.compareMode || "modtime";
    var compareText = compareLabel(compareMode);

    if (!themeApplied) {
      themeApplied = true;
      var stored = null;
      try { stored = localStorage.getItem("drivesync_mode"); } catch (e) {}
      if (!stored && (cfg.theme === "light" || cfg.theme === "dark")) {
        document.documentElement.setAttribute("data-mode", cfg.theme);
        updateThemeButton();
      }
    }

    var activeRemoteObj = null;
    (s.remotes || []).forEach(function (rm) {
      if (rm.name === s.activeRemote) activeRemoteObj = rm;
    });
    var showSharedWarn = activeRemoteObj ? !activeRemoteObj.hasCustomClient : !cfg.useCustomClient;
    var connLabel = connected
      ? (sync.running ? ("Syncing " + s.activeRemote) : ("Connected " + s.activeRemote))
      : (remoteExists ? ("Sign-in needed " + s.activeRemote) : "Not connected");
    $("connChip").textContent = connLabel;
    $("connChip").className = "chip " + (!connected ? "chip--bad" : (sync.running ? "chip--accent" : "chip--ok"));
    var cp = s.checkpoint || {};
    var resumable = !!cp.resumable && !sync.running;
    var netOn = s.networkOnline !== false;
    $("netChip").textContent = netOn ? "Network online" : "Network offline";
    $("netChip").className = "chip " + (netOn ? "chip--ok" : "chip--bad");

    function folderLine(syncObj) {
      var total = Number(syncObj.folderTotal) || 0;
      if (total > 0) return "Folder " + ((syncObj.folderIndex || 0) + 1) + " of " + total;
      return "";
    }
    $("topSub").textContent = sync.waitingNetwork
      ? ("Waiting for network at " + (sync.currentLocal || cp.currentLocal || "active folder"))
      : (sync.running
        ? ("Copying " + (sync.currentLocal || "files") + (folderLine(sync) ? " (" + folderLine(sync) + ")" : ""))
        : (resumable ? "Paused mid-run. Resume continues the unfinished copy." : "One-way backup active. Drive files are never deleted on sync."));

    $("btnStart").hidden = !!sync.running;
    $("btnStart").textContent = resumable ? "Resume sync" : "Start sync";
    $("btnFresh").hidden = !!sync.running || !resumable;
    $("btnRetryFailed").hidden = !!sync.running || !(cp.failedFiles && cp.failedFiles.length);
    $("btnDryRun").disabled = !!sync.running || !connected;
    $("btnStart").disabled = !!sync.running || !connected;
    $("btnStop").hidden = !sync.running;

    if (!connected && remoteExists) {
      $("noticeBanner").hidden = false;
      $("noticeBanner").className = "banner banner--bad";
      $("noticeText").textContent = "Sign-in is incomplete for " + s.activeRemote + ". Finish it in Accounts.";
    } else if (!connected) {
      $("noticeBanner").hidden = false;
      $("noticeBanner").className = "banner banner--bad";
      $("noticeText").textContent = "Connect a Google Drive account before syncing.";
    } else if (showSharedWarn) {
      $("noticeBanner").hidden = false;
      $("noticeBanner").className = "banner";
      $("noticeText").textContent = "This remote still uses rclone's shared Drive client, which Google throttles. Add your own client id in Accounts.";
    } else {
      $("noticeBanner").hidden = true;
    }

    if ($("btnCompareStatus")) {
      $("btnCompareStatus").textContent = "Compare: " + compareText;
      $("btnCompareStatus").className = "chip chip-action " + (compareMode === "size" ? "chip--accent" : "chip--cool");
    }
    if ($("skipHint")) {
      $("skipHint").textContent = compareMode === "size"
        ? "Same path and same size stayed on Drive. Switch to Size + modified time in Settings to upload same-size code edits."
        : "Unchanged files stayed on Drive (" + compareText + "). Code and content edits upload automatically.";
    }

    var uploading = (sync.transferring || []).length;
    var skipped = sync.skipped != null ? sync.skipped : (sync.checks || 0);
    var examined = (sync.checks || 0) + (sync.transfers || 0);
    var elapsedSec = Number(sync.elapsedTime) || 0;
    var sentBytes = Number(sync.bytes) || 0;
    var sessionAvg = (sentBytes > 0 && elapsedSec > 1) ? (sentBytes / elapsedSec) : 0;
    var currentSpeed = Number(sync.currentSpeed);
    if (!(currentSpeed > 0)) currentSpeed = Number(sync.speed) || 0;
    var avgSpeed = sessionAvg || Number(sync.averageSpeed) || Number(sync.speed) || 0;
    var pct = sync.totalBytes > 0
      ? Math.min(100, Math.round((sync.bytes / sync.totalBytes) * 1000) / 10)
      : (!sync.running && !resumable && sync.lastCompleted ? 100 : 0);

    var sendingLive = 0;
    var finishingLive = 0;
    (sync.transferring || []).forEach(function (tr) {
      var slot = workerSlot(tr);
      if (slot.finishing) finishingLive++;
      else if (slot.sending) sendingLive++;
    });
    if (!window._filePace) window._filePace = { xfer: -1, bytes: -1, movedAt: 0 };
    var filePace = window._filePace;
    var xferNow = Number(sync.transfers) || 0;
    var movedNow = Date.now();
    if (filePace.xfer >= 0 && (xferNow > filePace.xfer || sentBytes > filePace.bytes + 4096)) filePace.movedAt = movedNow;
    filePace.xfer = xferNow;
    filePace.bytes = sentBytes;
    var filesMoving = !!(sync.running && filePace.movedAt && (movedNow - filePace.movedAt) < 6000);
    var busyLive = sendingLive + finishingLive;
    var pace = settlePace(sync.running ? currentSpeed : 0, busyLive);
    if (filesMoving || busyLive > 0) {
      pace.quiet = false;
      pace.quietN = 0;
    }
    var speedEl = $("statSpeed");
    setText("statSpeed", fmtBytes(pace.shown) + "/s", true);
    if (speedEl) speedEl.classList.toggle("is-quiet", pace.quiet && !filesMoving && busyLive === 0);
    var shownSend = busyLive > 0 ? busyLive : pace.send;
    var compareWorkers = cfg.checkers || 32;
    var paceLine = sync.running
      ? (filesMoving && busyLive === 0
        ? ("Between files, " + compareWorkers + " checkers active")
        : (pace.quiet && busyLive === 0
          ? ("Waiting on Drive, " + compareWorkers + " checkers running")
          : (sendingLive + " sending, " + finishingLive + " finishing, " + compareWorkers + " checking")))
      : (resumable ? "Copy paused, ready to resume" : "Idle, ready to compare and upload");
    setText("liveParallel", paceLine, true);
    setText("statBytes", fmtBytes(sync.bytes || 0));
    $("statBytesOf").textContent = "of " + fmtBytes(sync.totalBytes || 0) + " queued";
    setText("statAvg", fmtBytes(avgSpeed) + "/s");

    var etaSec = sync.eta;
    var remainBytes = Math.max(0, (sync.totalBytes || 0) - sentBytes);
    if (sync.running && sessionAvg > 50 * 1024 && remainBytes > 0 && !(currentSpeed > 50 * 1024)) etaSec = remainBytes / sessionAvg;
    var etaText = "Idle";
    if (sync.running) {
      var etaValid = etaSec !== null && etaSec !== undefined && isFinite(etaSec) && etaSec >= 0;
      etaText = etaValid
        ? ("ETA " + fmtEta(etaSec) + " (elapsed " + fmtEta(sync.elapsedTime) + ")")
        : ("Elapsed " + fmtEta(sync.elapsedTime));
    } else if (sync.summaryReady) {
      etaText = sync.lastCompleted ? "Last run complete" : "Last run paused";
    }
    $("statEta").textContent = etaText;
    setText("statUploading", String(shownSend), true);
    $("statConfigured").textContent = "Max " + (cfg.transfers || 16) + " transfers, " + compareWorkers + " checkers";
    setText("statSkipped", String(skipped));
    $("statSkippedBytes").textContent = fmtBytes(sync.skippedBytes || 0) + " unchanged";
    setText("statChecked", String(examined));
    $("statCheckedNote").textContent = skipped + " skipped, " + (sync.transfers || 0) + " uploaded";
    setText("statErrors", String(sync.errors || 0));
    $("statFolder").textContent = sync.running ? (sync.currentLocal || "Comparing") : (resumable ? "Paused" : "Idle");

    var fill = $("mainProgressFill");
    fill.style.transform = "scaleX(" + (pct / 100) + ")";
    fill.classList.toggle("progress-fill--ok", !sync.running && !resumable && !!sync.lastCompleted);
    $("mainProgressTrack").setAttribute("aria-valuenow", String(Math.round(pct)));
    if ($("progressPct")) $("progressPct").textContent = Math.round(pct) + "%";

    $("progressTitle").textContent = sync.waitingNetwork
      ? "Waiting for network"
      : (sync.running
        ? ((sync.dryRun ? "Dry run: " : (sync.resumedRun ? "Resuming: " : "Copying: ")) + (sync.currentLocal || "files"))
        : (resumable ? "Paused mid-copy" : (sync.summaryReady ? "Backup up to date" : "Ready to sync")));
    $("progressMeta").textContent = sync.waitingNetwork
      ? ("Resumes automatically at " + (sync.currentLocal || "current folder") + " when online.")
      : (sync.running
        ? ((folderLine(sync) ? folderLine(sync) + ", " : "") + "comparing by " + compareText.toLowerCase() + ".")
        : (resumable
          ? ("Paused at " + (cp.currentLocal || "unfinished folder") + (Number(cp.folderTotal) > 0 ? (" (" + ((cp.folderIndex || 0) + 1) + " of " + cp.folderTotal + ")") : "") + ". Edited folders re-check automatically.")
          : ("One-way copy comparing by " + compareText.toLowerCase() + ".")));
    drawSpark(sync.speedHistory || []);

    if (resumable || sync.summaryReady) {
      $("summaryBar").hidden = false;
      $("summaryText").textContent = resumable
        ? (cp.statusText || sync.lastStatus || "Paused. Resume continues where the copy left off.")
        : (sync.summaryStopped
          ? ("Stopped. " + (sync.summaryText || ""))
          : (sync.summaryText || "Copy finished."));
    } else {
      $("summaryBar").hidden = true;
    }

    renderDropList(cp.failedFiles || []);
    paintActiveTransfers(sync, uploading);
    renderActivityPanes(s);

    var folders = cfg.folders || [];
    $("folderSummaryMeta").textContent = folders.length + (folders.length === 1 ? " folder" : " folders");
    var doneKeys = {};
    (cp.done || []).forEach(function (k) { doneKeys[String(k).toLowerCase()] = true; });
    var nextOvSig = JSON.stringify({
      folders: folders,
      activeRemote: s.activeRemote,
      running: !!sync.running,
      waitingNetwork: !!sync.waitingNetwork,
      currentLocal: sync.currentLocal || "",
      cpLocal: cp.currentLocal || "",
      resumable: resumable,
      done: cp.done || []
    });
    if (nextOvSig !== overviewFoldersSig) {
      overviewFoldersSig = nextOvSig;
      $("overviewFoldersBody").innerHTML = folders.length
        ? folders.map(function (f) {
            var key = String(f.localPath || "").replace(/\\+$/, "") + "|" + String(f.remotePath || "").replace(/^\/+|\/+$/g, "");
            var isCurrent = (sync.running || resumable) && (sync.currentLocal === f.localPath || cp.currentLocal === f.localPath) && !doneKeys[key.toLowerCase()];
            var isDone = !!doneKeys[key.toLowerCase()];
            var badge = !f.enabled
              ? "<span class=\"chip\">Off</span>"
              : (sync.running && sync.currentLocal === f.localPath
                ? "<span class=\"chip chip--accent\">" + (sync.waitingNetwork ? "Waiting" : "Copying") + "</span>"
                : (isDone ? "<span class=\"chip chip--ok\">Finished</span>" : (isCurrent && resumable ? "<span class=\"chip chip--accent\">Resume here</span>" : "<span class=\"chip\">Ready</span>")));
            var remoteFull = s.activeRemote + ":" + f.remotePath;
            var syncDis = (!f.enabled || !!sync.running) ? " disabled" : "";
            return "<tr><td class=\"mono-path\" title=\"" + esc(f.localPath) + "\">" + esc(f.localPath) + "</td>" +
              "<td class=\"mono-path\" title=\"" + esc(remoteFull) + "\">" + esc(remoteFull) + "</td>" +
              "<td>" + badge + "</td>" +
              "<td><div class=\"cell-actions\">" +
              "<button type=\"button\" class=\"btn btn--sm\" data-ov-sync=\"" + esc(f.localPath) + "\"" + syncDis + ">Sync</button>" +
              "<button type=\"button\" class=\"btn btn--sm\" data-ov-open=\"" + esc(f.localPath) + "\">Open</button>" +
              "</div></td></tr>";
          }).join("")
        : "<tr><td colspan=\"4\" class=\"empty-state\">No folders yet. Add one in Folders.</td></tr>";
    }

    var qv = quotaView(s.quota);
    $("dashQuotaUsed").textContent = qv.total > 0 ? (fmtBytes(qv.totalUsed) + " of " + fmtBytes(qv.total)) : "Unavailable";
    $("dashQuotaDetail").textContent = qv.total > 0
      ? ("Free " + fmtBytes(qv.free) + ", Trash " + fmtBytes(qv.trash) + ", Other " + fmtBytes(qv.other))
      : "Connect an account to read quota.";
    $("dashQuotaFill").style.transform = "scaleX(" + (qv.pct / 100) + ")";

    var pUrl = s.pendingAuthUrl || "";
    $("pendingAuthBanner").hidden = !pUrl;
    if (pUrl) {
      $("pendingAuthUrlText").textContent = pUrl;
      $("lnkOpenAuthUrl").href = pUrl;
    }
    var aErr = s.authError || "";
    $("authErrorBanner").hidden = !aErr || !!pUrl;
    if (aErr) $("authErrorText").textContent = aErr;

    $("accActiveName").textContent = connected
      ? ("Connected " + s.activeRemote)
      : (remoteExists ? ("Sign-in needed " + s.activeRemote) : "Not connected");
    $("accClientType").textContent = connected
      ? (showSharedWarn ? "Shared rclone client. Google rate-limits this." : "Custom Google OAuth client.")
      : (remoteExists ? "This remote has no token yet. Complete sign-in." : "Connect a Google account to start.");
    $("btnAddAccount").hidden = connected;
    if (!connected && !$("btnAddAccount").classList.contains("is-feedback")) {
      $("btnAddAccount").textContent = remoteExists ? ("Complete sign-in for " + s.activeRemote) : "Connect Google account";
    }
    $("btnNewRemote").hidden = !connected;

    var customConfigured = activeRemoteObj ? !!activeRemoteObj.hasCustomClient : !!cfg.useCustomClient;
    var customReady = connected && customConfigured;
    $("clientModeChip").textContent = customReady
      ? "Custom OAuth client"
      : (customConfigured ? "Custom client, sign-in still needed" : "Shared rclone client");
    $("clientModeChip").className = "chip " + (customReady ? "chip--ok" : "chip--accent");
    if (!$("btnUseCustomClient").classList.contains("is-feedback")) {
      $("btnUseCustomClient").textContent = customReady
        ? "Custom OAuth client active"
        : (customConfigured ? "Authorize custom OAuth client" : "Switch to custom OAuth client");
    }
    $("btnUseCustomClient").disabled = customReady;
    $("btnUseSharedClient").disabled = !remoteExists || !customConfigured;
    $("inpClientSecret").placeholder = cfg.hasSavedSecret
      ? "Saved locally (leave blank to keep it)"
      : "Desktop client secret";

    var typedRemote = ($("inpRemoteName").value || "").trim();
    var knownRemote = false;
    (s.remotes || []).forEach(function (rm) {
      if (rm.name === typedRemote && rm.hasToken) knownRemote = true;
    });
    if (!$("btnSaveApiAuth").classList.contains("is-feedback")) {
      $("btnSaveApiAuth").textContent = knownRemote ? "Save credentials" : "Save and authorize";
    }

    $("quotaUsedText").textContent = qv.total > 0 ? (fmtBytes(qv.totalUsed) + " of " + fmtBytes(qv.total)) : "Unavailable";
    $("quotaFreeText").textContent = qv.total > 0
      ? ("Drive files " + fmtBytes(qv.used) + " (" + fmtBytesSI(qv.used) + "). Other " + fmtBytes(qv.other) + ". Trash " + fmtBytes(qv.trash) + ". Free " + fmtBytes(qv.free) + ".")
      : "Connect Google Drive to view quota.";
    $("quotaFill").style.transform = "scaleX(" + (qv.pct / 100) + ")";

    var remotes = s.remotes || [];
    $("remoteCountMeta").textContent = remotes.length + (remotes.length === 1 ? " remote" : " remotes");
    var nextAccSig = JSON.stringify({ remotes: remotes, active: s.activeRemote });
    if (nextAccSig !== accountsSignature) {
      accountsSignature = nextAccSig;
      $("accountsTableBody").innerHTML = remotes.length
        ? remotes.map(function (rm) {
            var active = rm.name === s.activeRemote;
            var authBadge = rm.hasToken
              ? (active ? "<span class=\"chip chip--cool\">Active</span>" : "<span class=\"chip chip--ok\">Authorized</span>")
              : "<span class=\"chip chip--bad\">Sign-in required</span>";
            return "<tr>" +
              "<td class=\"measured\">" + esc(rm.name) + "</td>" +
              "<td>" + (rm.hasCustomClient ? "<span class=\"chip chip--ok\">Custom client</span>" : "<span class=\"chip chip--accent\">Shared client</span>") + "</td>" +
              "<td>" + authBadge + "</td>" +
              "<td><div class=\"cell-actions\">" +
              (active ? "" : "<button type=\"button\" class=\"btn btn--sm\" data-act-select=\"" + esc(rm.name) + "\">Set active</button>") +
              "<button type=\"button\" class=\"btn btn--sm\" data-act-reauth=\"" + esc(rm.name) + "\">Re-auth</button>" +
              "<button type=\"button\" class=\"btn btn--sm btn--danger\" data-act-del=\"" + esc(rm.name) + "\">Disconnect</button>" +
              "</div></td></tr>";
          }).join("")
        : "<tr><td colspan=\"4\" class=\"empty-state\">No Google Drive accounts yet.</td></tr>";

      document.querySelectorAll("[data-act-select]").forEach(function (b) {
        b.addEventListener("click", function () {
          api("POST", "/api/account/select", { name: b.getAttribute("data-act-select") }).then(pollState);
        });
      });
      document.querySelectorAll("[data-act-reauth]").forEach(function (b) {
        b.addEventListener("click", function () {
          flashButton(b, "Opening…");
          api("POST", "/api/account/connect", { name: b.getAttribute("data-act-reauth") }).then(pollState);
        });
      });
      document.querySelectorAll("[data-act-del]").forEach(function (b) {
        b.addEventListener("click", function () {
          var name = b.getAttribute("data-act-del");
          if (!window.confirm("Disconnect " + name + "? This removes that remote from rclone.")) return;
          api("POST", "/api/account/disconnect", { name: name }).then(pollState);
        });
      });
    }

    var nextFoldersSig = JSON.stringify(folders);
    if (nextFoldersSig !== foldersSignature) {
      renderLibraryQuickFolders(folders);
    }
    renderLibraryState(s);
    var activeTag = document.activeElement ? document.activeElement.tagName : "";
    if (nextFoldersSig !== foldersSignature && activeTag !== "INPUT") {
      foldersSignature = nextFoldersSig;
      renderFoldersEdit(folders);
    }
    if (!dirty.excludes && document.activeElement !== $("txtExcludes")) {
      $("txtExcludes").value = s.excludes || "";
      syncExcludeChips();
    }
    if (s.preview && $("previewNote")) {
      var pv = s.preview;
      var bd = $("previewBreakdown");
      if (pv.running) {
        $("previewNote").textContent = "Counting files in " + (pv.path || "the folders") + "…";
        if (bd) bd.hidden = true;
      } else if (pv.error) {
        $("previewNote").textContent = pv.error;
        if (bd) bd.hidden = true;
      } else if (pv.files) {
        var bits = [pv.files + " files", fmtBytes(pv.bytes || 0)];
        if (pv.capped) bits.push("scan stopped at 250,000 files");
        if (pv.largest && pv.largest.length) bits.push("Largest: " + pv.largest.slice(0, 3).join("; "));
        if (pv.busiest && pv.busiest.length) bits.push("Most files: " + pv.busiest.slice(0, 3).join("; "));
        $("previewNote").textContent = bits.join(". ") + ".";
        if (bd) {
          var pf = pv.perFolder || [];
          bd.hidden = !pf.length;
          bd.innerHTML = pf.length ? pf.map(function (line) { return "<li>" + esc(line) + "</li>"; }).join("") : "";
        }
      }
    }
    var activeId = document.activeElement ? document.activeElement.id : "";
    var settingIds = [
      "numTransfers", "numCheckers", "selChunkSize", "numPacer", "numTps", "numMinAge",
      "numBwlimit", "numQuietStart", "numQuietEnd", "numQuietCap", "selOrder", "selCompare",
      "chkHourly", "chkAutostart", "chkResume", "chkQuiet", "chkMetered", "chkVerbose",
      "chkWatch", "chkPipeline", "chkNotify"
    ];
    if (!dirty.settings && settingIds.indexOf(activeId) === -1) {
      $("numTransfers").value = cfg.transfers || 16;
      $("numCheckers").value = cfg.checkers || 32;
      $("selChunkSize").value = String(effectiveChunk(cfg.transfers || 16, cfg.chunkSizeMb || 128));
      $("numPacer").value = cfg.pacerMinSleepMs || 10;
      $("numTps").value = cfg.tpsLimit || 0;
      $("numMinAge").value = cfg.minAgeMinutes || 0;
      if ($("selOrder")) $("selOrder").value = cfg.orderBy || "size,descending";
      if ($("selCompare")) {
        $("selCompare").value = compareMode;
        updateCompareHint();
      }
      if ($("numBwlimit")) $("numBwlimit").value = cfg.bwlimitMb || 0;
      if ($("numQuietStart")) $("numQuietStart").value = cfg.quietStartHour == null ? 22 : cfg.quietStartHour;
      if ($("numQuietEnd")) $("numQuietEnd").value = cfg.quietEndHour == null ? 7 : cfg.quietEndHour;
      if ($("numQuietCap")) $("numQuietCap").value = cfg.quietBwlimitMb == null ? 1 : cfg.quietBwlimitMb;
      if ($("chkQuiet")) $("chkQuiet").checked = !!cfg.quietHours;
      if ($("chkMetered")) $("chkMetered").checked = !!cfg.pauseOnMetered;
      if ($("chkVerbose")) $("chkVerbose").checked = true;
      if ($("chkWatch")) $("chkWatch").checked = !!cfg.watchFolders;
      if ($("chkPipeline")) $("chkPipeline").checked = !!cfg.pipelineFolders;
      $("chkHourly").checked = !!s.scheduleEnabled;
      $("chkAutostart").checked = !!s.autostartEnabled;
      $("chkResume").checked = cfg.resumeOnLaunch !== false;
      if ($("chkNotify")) $("chkNotify").checked = cfg.notifyOnComplete !== false;
      updateChunkExplain();
    }
    if (!dirty.auth && ["inpRemoteName", "inpClientId", "inpClientSecret", "inpRootFolderId"].indexOf(activeId) === -1) {
      if (s.activeRemote) $("inpRemoteName").value = s.activeRemote;
      $("inpClientId").value = cfg.clientId || "";
      $("inpRootFolderId").value = cfg.rootFolderId || "";
    }

    if (s.review && (s.review.running || s.review.scanned || s.review.error)) reviewBlocked = "";
    renderReviewChrome(s.review || {});
    maybeLoadReview(s.review || {});
    var revSig = s.review ? [
      (s.review.running ? 1 : 0),
      (s.review.deleting ? 1 : 0),
      (s.review.restoring ? 1 : 0),
      s.review.status || "",
      s.review.restoreStatus || "",
      s.review.deleteStatus || "",
      s.review.count || 0,
      s.review.error || "",
      reviewItems.length,
      reviewBlocked
    ].join("|") : "";
    if (revSig !== reviewPaintSig) {
      reviewPaintSig = revSig;
      if ($("reviewBody")) renderReviewList();
    }
  }

  function updateChunkExplain() {
    var transfers = Number($("numTransfers").value) || 16;
    var requestedChunk = Number($("selChunkSize").value) || 128;
    var chunk = effectiveChunk(transfers, requestedChunk);
    var box = $("settingsError");
    if (String(chunk) !== String($("selChunkSize").value)) $("selChunkSize").value = String(chunk);
    if (box) {
      box.hidden = true;
      box.textContent = "";
    }
    var memory = transfers * chunk;
    var note = transfers + " files use " + chunk + " MB chunks, about " + memory + " MB of chunk memory.";
    if (transfers > 16) note += " The read-ahead buffer is 8 MB each so total stays inside 2 GB.";
    else note += " The read-ahead buffer is 16 MB each.";
    if (requestedChunk !== chunk) note += " " + requestedChunk + " MB with " + transfers + " files would pass 2 GB, so the chunk is lowered.";
    $("chunkExplain").textContent = note;
  }

  function syncExcludeChips() {
    var lines = ($("txtExcludes").value || "").split(/\r?\n/).map(function (l) { return l.trim().toLowerCase(); }).filter(Boolean);
    document.querySelectorAll("[data-exclude]").forEach(function (btn) {
      var rule = (btn.getAttribute("data-exclude") || "").toLowerCase();
      btn.setAttribute("aria-pressed", lines.indexOf(rule) >= 0 ? "true" : "false");
    });
  }

  function renderFoldersEdit(folders) {
    $("foldersEditBody").innerHTML = folders.length
      ? folders.map(function (f, i) {
          return "<tr>" +
            "<td><input type=\"checkbox\" data-ftoggle=\"" + i + "\" " + (f.enabled ? "checked" : "") + " aria-label=\"Enable folder\"></td>" +
            "<td class=\"mono-path\">" + esc(f.localPath) + "</td>" +
            "<td><input class=\"input\" data-fremote=\"" + i + "\" value=\"" + esc(f.remotePath) + "\"></td>" +
            "<td><label class=\"checkbox-row\"><input type=\"checkbox\" data-fzip=\"" + i + "\" " + (f.archiveUpload ? "checked" : "") + " aria-label=\"Zip folder as one file\"><span>Zip</span></label></td>" +
            "<td><div class=\"cell-actions\">" +
            "<button type=\"button\" class=\"btn btn--sm\" data-fup=\"" + i + "\">Up</button>" +
            "<button type=\"button\" class=\"btn btn--sm\" data-fdown=\"" + i + "\">Down</button>" +
            "<button type=\"button\" class=\"btn btn--sm\" data-fopen=\"" + i + "\">Open</button>" +
            "<button type=\"button\" class=\"btn btn--sm\" data-fsync=\"" + i + "\">Sync</button>" +
            "<button type=\"button\" class=\"btn btn--sm btn--danger\" data-fdel=\"" + i + "\">Remove</button>" +
            "</div></td></tr>";
        }).join("")
      : "<tr><td colspan=\"5\" class=\"empty-state\">No folders yet. Add a folder to copy.</td></tr>";

    document.querySelectorAll("[data-fzip]").forEach(function (chk) {
      chk.addEventListener("change", function () {
        var idx = Number(chk.getAttribute("data-fzip"));
        latestState.config.folders[idx].archiveUpload = chk.checked;
        api("POST", "/api/folders/save", { folders: latestState.config.folders }).then(pollState);
      });
    });
    document.querySelectorAll("[data-ftoggle]").forEach(function (chk) {
      chk.addEventListener("change", function () {
        var idx = Number(chk.getAttribute("data-ftoggle"));
        latestState.config.folders[idx].enabled = chk.checked;
        api("POST", "/api/folders/save", { folders: latestState.config.folders }).then(pollState);
      });
    });
    document.querySelectorAll("[data-fremote]").forEach(function (inp) {
      inp.addEventListener("change", function () {
        var idx = Number(inp.getAttribute("data-fremote"));
        latestState.config.folders[idx].remotePath = inp.value.trim();
        api("POST", "/api/folders/save", { folders: latestState.config.folders }).then(pollState);
      });
    });
    document.querySelectorAll("[data-fdel]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var idx = Number(btn.getAttribute("data-fdel"));
        latestState.config.folders.splice(idx, 1);
        api("POST", "/api/folders/save", { folders: latestState.config.folders }).then(pollState);
      });
    });
    document.querySelectorAll("[data-fup]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        api("POST", "/api/folders/move", { index: Number(btn.getAttribute("data-fup")), dir: -1 }).then(pollState);
      });
    });
    document.querySelectorAll("[data-fdown]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        api("POST", "/api/folders/move", { index: Number(btn.getAttribute("data-fdown")), dir: 1 }).then(pollState);
      });
    });
    document.querySelectorAll("[data-fopen]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var idx = Number(btn.getAttribute("data-fopen"));
        var folder = latestState.config.folders[idx];
        if (folder) api("POST", "/api/folders/open", { localPath: folder.localPath });
      });
    });
    document.querySelectorAll("[data-fsync]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var idx = Number(btn.getAttribute("data-fsync"));
        var folder = latestState.config.folders[idx];
        if (!folder) return;
        api("POST", "/api/folders/sync-one", { localPath: folder.localPath }).then(function (res) {
          if (res && res.error) window.alert(res.error);
          pollState();
        });
      });
    });
  }

  function highlight(text, q) {
    var src = String(text || "");
    if (!q) return esc(src);
    var lower = src.toLowerCase();
    var needle = q.toLowerCase();
    var out = "";
    var i = 0;
    while (i < src.length) {
      var at = lower.indexOf(needle, i);
      if (at < 0) { out += esc(src.slice(i)); break; }
      out += esc(src.slice(i, at)) + "<mark class=\"hit\">" + esc(src.slice(at, at + needle.length)) + "</mark>";
      i = at + needle.length;
    }
    return out;
  }

  function visibleReviewItems() {
    var q = reviewQuery.toLowerCase();
    return reviewItems.filter(function (it) {
      if (dismissed[it.path]) return false;
      if (!q) return true;
      var blob = ((it.name || "") + " " + (it.path || "") + " " + (it.mapping || "")).toLowerCase();
      return blob.indexOf(q) >= 0;
    }).sort(function (a, b) {
      var am = (a.mapping || "").toLowerCase();
      var bm = (b.mapping || "").toLowerCase();
      if (am < bm) return -1;
      if (am > bm) return 1;
      var ap = (a.path || "").toLowerCase();
      var bp = (b.path || "").toLowerCase();
      if (ap < bp) return -1;
      if (ap > bp) return 1;
      return 0;
    });
  }

  function selectedCount() {
    var n = 0;
    Object.keys(selected).forEach(function (k) { if (selected[k]) n++; });
    return n;
  }

  function renderReviewChrome(rev) {
    rev = rev || {};
    var busy = !!rev.running || !!rev.deleting || !!rev.restoring;
    var status = "No review yet.";
    if (rev.restoring) status = rev.restoreStatus || "Restoring selected items to this PC…";
    else if (rev.deleting) status = rev.deleteStatus || "Moving selected items to Drive trash.";
    else if (rev.running) status = rev.status || "Listing Drive.";
    else if (lastReviewAction === "restore" && rev.restoreStatus) status = rev.restoreStatus;
    else if (rev.error) status = rev.error;
    else if (rev.scanned) status = rev.status || "Review ready.";
    else if (reviewBlocked) status = reviewBlocked;
    else if (reviewPending) status = "Listing mapped Drive folders.";
    $("reviewStatus").textContent = status;
    $("reviewWarning").hidden = !rev.warning;
    $("reviewWarning").textContent = rev.warning || "";
    $("btnReviewScan").disabled = busy;
    $("btnTrashSelected").disabled = busy || selectedCount() === 0;
    if ($("btnRestoreSelected")) $("btnRestoreSelected").disabled = busy || selectedCount() === 0;
    $("btnKeepDrive").disabled = selectedCount() === 0;
  }

  function renderReviewList() {
    var rev = (latestState && latestState.review) || {};
    var rows = visibleReviewItems();
    var html = [];
    var lastGroup = null;
    if (rev.running && !rows.length) {
      html.push("<tr><td colspan=\"6\" class=\"empty-state\">" + esc(rev.status || "Listing Drive.") + " Files show up here as they are found. A large folder can take several minutes.</td></tr>");
    } else if (reviewBlocked && !rev.scanned && !rev.running && !rows.length) {
      html.push("<tr><td colspan=\"6\" class=\"empty-state\">" + esc(reviewBlocked) + "</td></tr>");
    } else if (!rev.scanned && !rev.running && !rev.error) {
      html.push("<tr><td colspan=\"6\" class=\"empty-state\">Run a review to list Drive files that are missing on this laptop.</td></tr>");
    } else if (rev.error && !rows.length) {
      html.push("<tr><td colspan=\"6\" class=\"empty-state\">" + esc(rev.error) + " Try the review again.</td></tr>");
    } else if (!rows.length) {
      html.push("<tr><td colspan=\"6\" class=\"empty-state\">Nothing on Drive is missing from this laptop.</td></tr>");
    } else {
      rows.forEach(function (it) {
        if (it.mapping !== lastGroup) {
          lastGroup = it.mapping;
          html.push("<tr class=\"group-row\"><td colspan=\"6\">" + esc(it.mapping || "Drive") + "</td></tr>");
        }
        var checked = selected[it.path] ? " checked" : "";
        html.push(
          "<tr>" +
          "<td><input type=\"checkbox\" data-pick=\"1\" data-path=\"" + esc(it.path) + "\"" + checked + " aria-label=\"Select " + esc(it.name) + "\"></td>" +
          "<td>" + highlight(it.name, reviewQuery) + "</td>" +
          "<td class=\"mono-path\">" + highlight(it.path, reviewQuery) + "</td>" +
          "<td>" + (it.isDir ? "Folder" : "File") + "</td>" +
          "<td class=\"measured\">" + (it.isDir ? "Folder" : esc(fmtBytes(it.size || 0))) + "</td>" +
          "<td class=\"mono-path\">" + highlight(it.mapping, reviewQuery) + "</td>" +
          "</tr>"
        );
      });
    }
    $("reviewBody").innerHTML = html.join("");
    var total = reviewItems.filter(function (it) { return !dismissed[it.path]; }).length;
    var note = rows.length + " shown";
    if (reviewQuery) note += " of " + total;
    if (rev.truncated) note += ". List is capped.";
    note += ", " + selectedCount() + " selected";
    $("reviewCounts").textContent = note;
    renderReviewChrome(rev);
  }

  function maybeLoadReview(rev) {
    if (!rev) return;
    if (rev.running) {
      if ((rev.count || 0) > reviewItems.length && !reviewLoading) {
        reviewLoading = true;
        api("GET", "/api/review").then(function (data) {
          reviewLoading = false;
          if (data && data._status === 404) {
            reviewBlocked = OLD_BUILD;
            reviewPending = false;
            renderReviewList();
            return;
          }
          reviewItems = (data && data.items) || [];
          renderReviewList();
        }).catch(function () { reviewLoading = false; });
      }
      return;
    }
    if (!rev.scannedAt) return;
    if (rev.scannedAt === reviewSeenAt) return;
    reviewSeenAt = rev.scannedAt;
    reviewPending = false;
    reviewBlocked = "";
    api("GET", "/api/review").then(function (data) {
      if (data && data._status === 404) {
        reviewBlocked = OLD_BUILD;
        renderReviewList();
        return;
      }
      reviewItems = (data && data.items) || [];
      selected = {};
      dismissed = {};
      renderReviewList();
    }).catch(function (err) {
      if (err && err.status === 404) reviewBlocked = OLD_BUILD;
      renderReviewList();
    });
  }

  $("reviewBody").addEventListener("change", function (e) {
    var box = e.target;
    if (!box || !box.getAttribute || box.getAttribute("data-pick") !== "1") return;
    var path = box.getAttribute("data-path");
    if (box.checked) selected[path] = true;
    else delete selected[path];
    renderReviewList();
  });

  $("inpReviewSearch").addEventListener("input", function () {
    reviewQuery = $("inpReviewSearch").value || "";
    renderReviewList();
  });

  $("btnSelectShown").addEventListener("click", function () {
    visibleReviewItems().forEach(function (it) { selected[it.path] = true; });
    renderReviewList();
  });
  $("btnSelectNone").addEventListener("click", function () {
    selected = {};
    renderReviewList();
  });
  $("btnKeepDrive").addEventListener("click", function () {
    Object.keys(selected).forEach(function (path) {
      if (selected[path]) dismissed[path] = true;
    });
    selected = {};
    renderReviewList();
    $("reviewStatus").textContent = "Kept on Drive. Nothing was deleted.";
  });

  function askTrash(n) {
    return new Promise(function (resolve) {
      confirmResolver = resolve;
      $("confirmText").textContent = "Move " + n + " selected item" + (n === 1 ? "" : "s") + " to Google Drive trash?";
      $("confirmDialog").showModal();
    });
  }
  $("btnConfirmCancel").addEventListener("click", function () {
    $("confirmDialog").close();
    if (confirmResolver) confirmResolver(false);
    confirmResolver = null;
  });
  $("btnConfirmTrash").addEventListener("click", function () {
    $("confirmDialog").close();
    if (confirmResolver) confirmResolver(true);
    confirmResolver = null;
  });
  $("confirmDialog").addEventListener("cancel", function () {
    if (confirmResolver) confirmResolver(false);
    confirmResolver = null;
  });

  if ($("btnRestoreSelected")) {
    $("btnRestoreSelected").addEventListener("click", function () {
      var paths = Object.keys(selected).filter(function (k) { return selected[k] && !dismissed[k]; });
      if (!paths.length) return;
      lastReviewAction = "restore";
      flashButton($("btnRestoreSelected"), "Restoring…");
      api("POST", "/api/review/restore", { paths: paths }).then(function (res) {
        if (res && res._status === 404) {
          reviewBlocked = OLD_BUILD;
          $("reviewStatus").textContent = OLD_BUILD;
          return;
        }
        if (res && (res.ok === false || res.error)) {
          $("reviewStatus").textContent = res.error || "Restore could not start.";
          return;
        }
        notify("Restore started", "Downloading " + paths.length + " item(s) to this PC without overwriting existing files.");
        $("reviewStatus").textContent = "Restoring " + paths.length + " item(s) to this PC…";
        selected = {};
        pollState();
      });
    });
  }

  $("btnTrashSelected").addEventListener("click", function () {
    var paths = Object.keys(selected).filter(function (k) { return selected[k] && !dismissed[k]; });
    if (!paths.length) return;
    askTrash(paths.length).then(function (ok) {
      if (!ok) return;
      lastReviewAction = "delete";
      api("POST", "/api/review/delete", { paths: paths, confirmCount: paths.length }).then(function (res) {
        if (res && res._status === 404) {
          reviewBlocked = OLD_BUILD;
          $("reviewStatus").textContent = OLD_BUILD;
          return;
        }
        if (res && res.error) {
          $("reviewStatus").textContent = res.error;
          return;
        }
        $("reviewStatus").textContent = "Moving " + paths.length + " items to Drive trash.";
        selected = {};
        pollState();
      });
    });
  });

  $("btnReviewScan").addEventListener("click", function () {
    lastReviewAction = "scan";
    reviewItems = [];
    selected = {};
    dismissed = {};
    reviewSeenAt = "";
    reviewBlocked = "";
    reviewPending = true;
    $("reviewStatus").textContent = "Listing mapped Drive folders.";
    renderReviewList();
    notify("Review started", "Listing each mapped Drive folder. Files appear in this table as they are found.");
    api("POST", "/api/review/scan", {}).then(function (res) {
      if (res && res._status === 404) {
        reviewPending = false;
        reviewBlocked = "Review is not available in the program that is serving this page.";
        notify("Review did not start", reviewBlocked, "bad");
        renderReviewList();
        return;
      }
      if (res && res.error && res.ok === false) {
        reviewPending = false;
        reviewBlocked = res.error;
        renderReviewList();
        return;
      }
      pollState();
    }).catch(function (err) {
      reviewPending = false;
      reviewBlocked = (err && err.message) ? err.message : "Review did not start.";
      renderReviewList();
    });
  });
  $("btnOfferReview").addEventListener("click", function () { switchTab("review"); });

  function renderLogs() {
    var q = logSearch.toLowerCase();
    var filtered = logRows.filter(function (row) {
      if (row.id <= clearedBeforeLogId) return false;
      if (logFilter === "upload" && row.level !== "upload") return false;
      if (logFilter === "skip" && row.level !== "skip") return false;
      if (logFilter === "error" && row.level !== "error") return false;
      if (logFilter === "notice" && row.level !== "notice") return false;
      var shownText = plainLog(row.text);
      if (q && shownText.toLowerCase().indexOf(q) === -1 && row.text.toLowerCase().indexOf(q) === -1) return false;
      return true;
    });
    lastVisibleLogs = filtered.slice(-300);
    var el = $("logStream");
    if (!filtered.length) {
      el.innerHTML = "<div class=\"empty-state\">No matching log lines yet.</div>";
      return;
    }
    var nearBottom = (el.scrollHeight - el.scrollTop - el.clientHeight) < 60;
    el.innerHTML = lastVisibleLogs.map(function (r) {
      var cls = r.level === "error" ? "log-row log-row--error" : (r.level === "upload" ? "log-row log-row--ok" : (r.level === "skip" ? "log-row log-row--skip" : "log-row"));
      var chip = r.level === "error" ? "Error" : (r.level === "upload" ? "Uploaded" : (r.level === "skip" ? "On Drive" : (r.level === "notice" ? "Notice" : "Info")));
      return "<div class=\"" + cls + "\"><span>" + esc(r.time) + "</span><span>" + chip + "</span><span>" + esc(plainLog(r.text)) + "</span></div>";
    }).join("");
    if (nearBottom) el.scrollTop = el.scrollHeight;
  }

  document.querySelectorAll("[data-logfilter]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      logFilter = btn.getAttribute("data-logfilter");
      document.querySelectorAll("[data-logfilter]").forEach(function (b) {
        b.className = "btn btn--sm " + (b === btn ? "btn--primary" : "");
      });
      renderLogs();
    });
  });

  $("inpLogSearch").addEventListener("input", function () {
    logSearch = $("inpLogSearch").value || "";
    renderLogs();
  });
  if ($("btnClearLogView")) {
    $("btnClearLogView").addEventListener("click", function () {
      clearedBeforeLogId = lastLogId;
      renderLogs();
      flashButton($("btnClearLogView"), "Cleared");
    });
  }
  if ($("btnCopyLogs")) {
    $("btnCopyLogs").addEventListener("click", function () {
      var lines = lastVisibleLogs.map(function (r) {
        return r.time + "  [" + r.level + "]  " + plainLog(r.text);
      }).join("\n");
      if (!lines) {
        notify("Nothing to copy", "No visible log rows match the active filter.", "");
        return;
      }
      function done() { flashButton($("btnCopyLogs"), "Copied"); }
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(lines).then(done).catch(function () {});
      } else {
        var ta = document.createElement("textarea");
        ta.value = lines;
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        document.body.appendChild(ta);
        ta.select();
        try { document.execCommand("copy"); done(); } catch (e) {}
        document.body.removeChild(ta);
      }
    });
  }

  $("btnGoAccounts").addEventListener("click", function () { switchTab("accounts"); });
  $("btnStart").addEventListener("click", function () { api("POST", "/api/sync/start", { dryRun: false, fresh: false }).then(pollState); });
  $("btnFresh").addEventListener("click", function () {
    if (!window.confirm("Start over from the first folder? Files matching the active compare mode are still skipped. The saved resume point is cleared.")) return;
    api("POST", "/api/sync/start", { dryRun: false, fresh: true }).then(pollState);
  });
  $("btnRetryFailed").addEventListener("click", function () { api("POST", "/api/sync/retry-failed", {}).then(pollState); });
  $("failedList").addEventListener("change", function (ev) {
    var box = ev.target;
    if (!box || !box.getAttribute) return;
    var name = box.getAttribute("data-dropkey") || box.getAttribute("data-redrop");
    if (!name) return;
    dropSelected[name] = !!box.checked;
  });
  $("btnReuploadFailed").addEventListener("click", function () {
    var paths = [];
    var checked = 0;
    document.querySelectorAll("#failedList [data-redrop]").forEach(function (box) {
      if (!box.checked) return;
      checked++;
      var rel = box.getAttribute("data-redrop");
      if (rel) paths.push(rel);
    });
    if (!checked) {
      $("dropNote").textContent = "Select at least one file. Each checked file is copied into the same Drive folder.";
      return;
    }
    if (!paths.length) {
      $("dropNote").textContent = "Those checked files are not under a mapped folder on this laptop.";
      return;
    }
    flashButton($("btnReuploadFailed"), "Starting");
    $("dropNote").textContent = "Sending " + paths.length + " file(s) again into the same Drive folder.";
    function postRetry(url) {
      return fetch(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ paths: paths })
      }).then(function (r) {
        return r.text().then(function (text) {
          var data = {};
          try { data = text ? JSON.parse(text) : {}; } catch (e) { data = {}; }
          if (!data || typeof data !== "object") data = {};
          data._status = r.status;
          if (data.ok !== true && !data.error) data.error = "Re-upload did not start (HTTP " + r.status + ").";
          return data;
        });
      });
    }
    postRetry("/api/sync/retry-files").then(function (res) {
      if (res && (res._status === 404 || res.error === "Not found")) {
        return postRetry("http://127.0.0.1:48221/retry").catch(function () {
          return { ok: false, error: "Could not start the re-upload. This running program has no re-upload route, and the helper on port 48221 is not running. " + OLD_BUILD };
        });
      }
      return res;
    }).then(function (res) {
      if (!res || res.ok === false) {
        $("dropNote").textContent = (res && res.error) ? res.error : "Could not start the re-upload.";
        return;
      }
      $("dropNote").textContent = res.status || ("Re-uploading " + (res.started || paths.length) + " file(s) into the same Drive folder.");
    }).catch(function () {
      postRetry("http://127.0.0.1:48221/retry").then(function (res) {
        if (!res || res.ok === false) {
          $("dropNote").textContent = (res && res.error) ? res.error : ("Could not start the re-upload. The helper on port 48221 is not running. " + OLD_BUILD);
          return;
        }
        $("dropNote").textContent = res.status || ("Re-uploading " + (res.started || paths.length) + " file(s) into the same Drive folder.");
      }).catch(function () {
        $("dropNote").textContent = "Could not start the re-upload. /api/sync/retry-files did not return JSON, and the helper on port 48221 is not running. " + OLD_BUILD;
      });
    });
  });
  $("btnDryRun").addEventListener("click", function () { api("POST", "/api/sync/start", { dryRun: true, fresh: false }).then(pollState); });
  $("btnStop").addEventListener("click", function () { api("POST", "/api/sync/stop", {}).then(pollState); });
  $("btnAddFolder").addEventListener("click", function () { api("POST", "/api/folders/add", {}).then(pollState); });
  $("btnRefreshQuota").addEventListener("click", function () {
    flashButton($("btnRefreshQuota"), "Refreshing");
    api("POST", "/api/account/refresh", {}).then(function () { setTimeout(pollState, 1200); });
  });
  $("btnOpenLogs").addEventListener("click", function () { api("POST", "/api/open-logs", {}); });

  $("btnAddAccount").addEventListener("click", function () {
    flashButton($("btnAddAccount"), "Opening browser");
    api("POST", "/api/account/connect", {
      name: ($("inpRemoteName").value || "gdrive").trim(),
      clientId: $("inpClientId").value.trim(),
      clientSecret: $("inpClientSecret").value.trim(),
      rootFolderId: $("inpRootFolderId").value.trim()
    }).then(pollState);
  });

  $("btnNewRemote").addEventListener("click", function () {
    var existing = (latestState && latestState.remotes) ? latestState.remotes.length : 1;
    $("inpRemoteName").value = "gdrive" + (existing + 1);
    dirty.auth = true;
    $("inpRemoteName").focus();
  });

  function clientSwitchBlocked() {
    if (latestState && latestState.sync && latestState.sync.running) {
      $("clientSwitchStatus").textContent = "Pause this copy before switching clients. Then press Resume. Finished folders stay finished.";
      return true;
    }
    return false;
  }

  $("btnUseCustomClient").addEventListener("click", function () {
    if (clientSwitchBlocked()) return;
    var cid = $("inpClientId").value.trim();
    var csec = $("inpClientSecret").value.trim();
    var hasSaved = latestState && latestState.config && latestState.config.hasSavedSecret;
    if (!cid) {
      $("clientSwitchStatus").textContent = "Paste the Desktop client id first.";
      $("inpClientId").focus();
      return;
    }
    if (!csec && !hasSaved) {
      $("clientSwitchStatus").textContent = "Paste the Desktop client secret, then switch.";
      $("inpClientSecret").focus();
      return;
    }
    flashButton($("btnUseCustomClient"), "Switching");
    api("POST", "/api/account/switch-client", {
      name: ($("inpRemoteName").value || (latestState && latestState.activeRemote) || "gdrive").trim(),
      useCustom: true,
      clientId: cid,
      clientSecret: csec,
      rootFolderId: $("inpRootFolderId").value.trim()
    }).then(function (res) {
      if (!res || res.ok === false || res._status === 404) {
        $("clientSwitchStatus").textContent = (res && res.error && res.error !== "Not found")
          ? res.error
          : "This running program cannot switch clients. Pause, quit DriveSync from the tray, open it again, switch, then press Resume.";
        return;
      }
      $("clientSwitchStatus").textContent = "Check the browser to authorize the custom client. Resume continues at the unfinished folder.";
      pollState();
    });
  });

  $("btnUseSharedClient").addEventListener("click", function () {
    if (clientSwitchBlocked()) return;
    flashButton($("btnUseSharedClient"), "Switching");
    api("POST", "/api/account/switch-client", {
      name: ($("inpRemoteName").value || (latestState && latestState.activeRemote) || "gdrive").trim(),
      useCustom: false,
      rootFolderId: $("inpRootFolderId").value.trim()
    }).then(function (res) {
      if (!res || res.ok === false || res._status === 404) {
        $("clientSwitchStatus").textContent = (res && res.error && res.error !== "Not found")
          ? res.error
          : "This running program cannot switch clients. Pause, quit DriveSync from the tray, open it again, switch, then press Resume.";
        return;
      }
      $("clientSwitchStatus").textContent = "Check the browser to authorize the shared client. Resume continues at the unfinished folder.";
      pollState();
    });
  });

  $("btnCopyAuthUrl").addEventListener("click", function () {
    var u = latestState && latestState.pendingAuthUrl;
    if (u && navigator.clipboard) {
      navigator.clipboard.writeText(u).then(function () {
        flashButton($("btnCopyAuthUrl"), "Copied");
      }).catch(function () {});
    }
  });

  $("btnCancelAuth").addEventListener("click", function () {
    api("POST", "/api/account/cancel-auth", {}).then(pollState);
  });

  $("txtExcludes").addEventListener("input", function () {
    dirty.excludes = true;
    syncExcludeChips();
  });

  if ($("selCompare")) {
    $("selCompare").addEventListener("change", function () {
      dirty.settings = true;
      updateCompareHint();
    });
  }

  ["numTransfers", "numCheckers", "selChunkSize", "numPacer", "numTps", "numMinAge", "numBwlimit", "numQuietStart", "numQuietEnd", "numQuietCap", "selOrder", "chkHourly", "chkAutostart", "chkResume", "chkQuiet", "chkMetered", "chkVerbose", "chkWatch", "chkPipeline", "chkNotify"].forEach(function (id) {
    if (!$(id)) return;
    $(id).addEventListener("input", function () { dirty.settings = true; updateChunkExplain(); });
    $(id).addEventListener("change", function () { dirty.settings = true; updateChunkExplain(); });
  });
  ["inpRemoteName", "inpClientId", "inpClientSecret", "inpRootFolderId"].forEach(function (id) {
    $(id).addEventListener("input", function () { dirty.auth = true; });
  });

  $("btnSaveApiAuth").addEventListener("click", function () {
    var name = ($("inpRemoteName").value || "gdrive").trim();
    var knownRemote = false;
    ((latestState && latestState.remotes) || []).forEach(function (rm) {
      if (rm.name === name && rm.hasToken) knownRemote = true;
    });
    var endpoint = knownRemote ? "/api/account/save-credentials" : "/api/account/connect";
    flashButton($("btnSaveApiAuth"), knownRemote ? "Saved" : "Authorizing");
    api("POST", endpoint, {
      name: name,
      clientId: $("inpClientId").value.trim(),
      clientSecret: $("inpClientSecret").value.trim(),
      rootFolderId: $("inpRootFolderId").value.trim()
    }).then(function () {
      dirty.auth = false;
      $("inpClientSecret").value = "";
      pollState();
    });
  });

  $("btnSaveExcludes").addEventListener("click", function () {
    api("POST", "/api/excludes/save", { excludes: $("txtExcludes").value }).then(function () {
      dirty.excludes = false;
      flashButton($("btnSaveExcludes"), "Saved");
      pollState();
    });
  });

  document.querySelectorAll("[data-exclude]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var rule = btn.getAttribute("data-exclude");
      var lines = ($("txtExcludes").value || "").split(/\r?\n/).map(function (l) { return l.trim(); }).filter(Boolean);
      var idx = -1;
      for (var i = 0; i < lines.length; i++) {
        if (lines[i].toLowerCase() === rule.toLowerCase()) { idx = i; break; }
      }
      if (idx >= 0) lines.splice(idx, 1);
      else lines.push(rule);
      $("txtExcludes").value = lines.join("\n");
      dirty.excludes = true;
      syncExcludeChips();
    });
  });

  if ($("btnPreviewScan")) {
    $("btnPreviewScan").addEventListener("click", function () {
      api("POST", "/api/excludes/save", { excludes: $("txtExcludes").value }).then(function () {
        return api("POST", "/api/preview/scan", { localPath: "" });
      }).then(function () {
        if ($("previewNote")) $("previewNote").textContent = "Counting local files…";
        pollState();
      });
    });
  }

  document.querySelectorAll("[data-preset]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var parts = btn.getAttribute("data-preset").split(",");
      $("numTransfers").value = parts[0];
      $("selChunkSize").value = parts[1];
      dirty.settings = true;
      updateChunkExplain();
    });
  });

  function postAny(primary, fallback, body) {
    function once(url) {
      return fetch(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body || {})
      }).then(function (r) {
        return r.text().then(function (text) {
          var data = {};
          try { data = text ? JSON.parse(text) : {}; } catch (e) { data = {}; }
          if (!data || typeof data !== "object") data = {};
          data._status = r.status;
          return data;
        });
      });
    }
    return once(primary).then(function (res) {
      if (res && (res._status === 404 || res.error === "Not found")) return once(fallback);
      return res;
    });
  }

  function setLibraryCallout(id, text, isBad) {
    var el = $(id);
    if (!el) return;
    var msg = String(text || "").trim();
    el.textContent = msg;
    el.hidden = !msg;
    el.classList.toggle("callout--bad", !!isBad && !!msg);
  }

  function setChip(id, text, tone) {
    var el = $(id);
    if (!el) return;
    el.textContent = text;
    el.className = "chip" + (tone ? (" chip--" + tone) : "");
  }

  function renderLibraryQuickFolders(folders) {
    var wrap = $("bakQuickWrap");
    var list = $("bakQuickFolders");
    if (!wrap || !list) return;
    var items = (folders || []).filter(function (f) { return f && f.remotePath; });
    wrap.hidden = !items.length;
    if (!items.length) {
      list.innerHTML = "";
      return;
    }
    list.innerHTML = items.map(function (f) {
      return "<button type=\"button\" class=\"btn btn--sm\" data-bak-remote=\"" + esc(f.remotePath) + "\">" + esc(f.remotePath) + "</button>";
    }).join("");
  }

  if ($("bakQuickFolders")) {
    $("bakQuickFolders").addEventListener("click", function (ev) {
      var btn = ev.target.closest ? ev.target.closest("[data-bak-remote]") : null;
      if (!btn) return;
      var remotePath = btn.getAttribute("data-bak-remote") || "";
      $("bakRemote").value = remotePath;
      var localInput = $("bakLocal");
      if (localInput && (!localInput.value.trim() || localInput.getAttribute("data-autofill") === "1")) {
        var leaf = remotePath.split("/").filter(Boolean).pop() || "Folder";
        localInput.value = "D:\\DriveBackup\\" + leaf;
        localInput.setAttribute("data-autofill", "1");
      }
      setLibraryCallout("bakNote", "", false);
    });
  }
  if ($("bakLocal")) {
    $("bakLocal").addEventListener("input", function () {
      $("bakLocal").removeAttribute("data-autofill");
    });
  }

  var libraryLocalOverride = { bakNote: "", bakBad: false, bakAt: 0, mountNote: "", mountBad: false, mountAt: 0 };

  function renderLibraryState(s) {
    var connected = !!(s && s.connected);
    var cfg = (s && s.config) || {};
    var mount = (s && s.mount) || null;
    var backup = (s && s.backup) || null;
    var now = Date.now();

    if (mount) {
      var mRunning = !!mount.running;
      var mLetter = (mount.letter || "G").toUpperCase();
      var winfspOk = mount.winfspInstalled !== false;

      if (mRunning) {
        setChip("mountStateChip", "Active " + mLetter + ":", "ok");
      } else if (!winfspOk) {
        setChip("mountStateChip", "WinFsp needed", "bad");
      } else if (mount.error) {
        setChip("mountStateChip", "Error", "bad");
      } else {
        setChip("mountStateChip", "Off", "");
      }

      if ($("btnMountOn")) $("btnMountOn").disabled = mRunning || !connected || !winfspOk;
      if ($("btnMountOff")) $("btnMountOff").disabled = !mRunning;
      if ($("btnMountOpen")) {
        $("btnMountOpen").hidden = !mRunning;
        $("btnMountOpen").textContent = "Open " + mLetter + ":\\";
      }
      if ($("mountLetter")) {
        $("mountLetter").disabled = mRunning;
        if (mRunning) $("mountLetter").value = mLetter;
        else if (!dirty.mount && document.activeElement !== $("mountLetter") && cfg && cfg.mountLetter) $("mountLetter").value = cfg.mountLetter;
      }
      if ($("mountRemote")) {
        $("mountRemote").disabled = mRunning;
        if (mRunning) $("mountRemote").value = mount.remotePath || "";
        else if (!dirty.mount && document.activeElement !== $("mountRemote") && cfg && cfg.mountRemote !== undefined) $("mountRemote").value = cfg.mountRemote || "";
      }
      if ($("chkMountAuto") && document.activeElement !== $("chkMountAuto")) {
        $("chkMountAuto").checked = !!(s && s.config && s.config.mountOnLaunch);
      }

      if (libraryLocalOverride.mountAt && (now - libraryLocalOverride.mountAt) < 4000) {
        setLibraryCallout("mountNote", libraryLocalOverride.mountNote, libraryLocalOverride.mountBad);
      } else if (mount.status) {
        setLibraryCallout("mountNote", mount.status, !!mount.error);
      } else if (!winfspOk) {
        setLibraryCallout("mountNote", "WinFsp is not installed, so a drive letter cannot start. Upload and download still work.", true);
      } else {
        setLibraryCallout("mountNote", "", false);
      }
      if ($("vfsCacheNote")) $("vfsCacheNote").textContent = "Drive-letter cache: " + fmtBytes(mount.cacheBytes || 0) + (mRunning ? ". Turn the letter off before clearing it." : ".");
      if ($("btnClearCache")) $("btnClearCache").disabled = mRunning;
    }

    if (backup) {
      var bRunning = !!backup.running;
      var bStatus = backup.status || "";
      var bErr = !!backup.error;
      if (bRunning) {
        setChip("bakStateChip", "Downloading", "cool");
      } else if (bErr) {
        setChip("bakStateChip", "Stopped", "bad");
      } else if (bStatus.indexOf("Download finished") === 0) {
        setChip("bakStateChip", "Finished", "ok");
      } else {
        setChip("bakStateChip", "Ready", "");
      }

      if ($("btnBackup")) $("btnBackup").disabled = bRunning || !connected;
      if ($("btnBackupCancel")) $("btnBackupCancel").disabled = !bRunning;
      var total = Number(backup.totalBytes) || 0;
      var sent = Number(backup.bytes) || 0;
      var pct = total > 0 ? Math.min(100, Math.round((sent / total) * 100)) : 0;
      if ($("bakProgressTrack")) $("bakProgressTrack").hidden = !bRunning && total <= 0;
      if ($("bakProgressFill")) $("bakProgressFill").style.transform = "scaleX(" + (pct / 100) + ")";
      if ($("bakProgressText")) {
        $("bakProgressText").textContent = bRunning || total > 0
          ? (fmtBytes(sent) + " of " + fmtBytes(total) + (pct ? ", " + pct + "%" : "") + (backup.speed ? ", " + fmtBytes(backup.speed) + "/s" : ""))
          : "";
      }

      if (libraryLocalOverride.bakAt && (now - libraryLocalOverride.bakAt) < 4000) {
        setLibraryCallout("bakNote", libraryLocalOverride.bakNote, libraryLocalOverride.bakBad);
      } else if (bStatus) {
        setLibraryCallout("bakNote", bStatus, bErr);
      }
    }
    renderDriveBrowser(s);
  }

  var driveBrowsePath = "";
  function renderDriveBrowser(s) {
    var box = $("driveList");
    if (!box) return;
    var browser = (s && s.driveBrowser) || {};
    if ($("driveListChip")) $("driveListChip").textContent = browser.path ? browser.path : "My Drive";
    if ($("driveListNote")) $("driveListNote").textContent = browser.busy ? "Loading this folder." : (browser.error || "");
    var items = browser.items || [];
    var q = driveQuery.toLowerCase();
    var visible = q
      ? items.filter(function (it) {
          var txt = ((it.name || "") + " " + (it.path || "")).toLowerCase();
          return txt.indexOf(q) >= 0;
        })
      : items;
    if (!visible.length) {
      box.innerHTML = browser.busy ? "" : ("<p class=\"empty-state\">" + (q ? "No matching folders or files in this Drive folder." : "Click Refresh to list this Drive folder.") + "</p>");
      return;
    }
    box.innerHTML = visible.map(function (it) {
      var path = it.path || it.name || "";
      return "<button type=\"button\" class=\"drive-row\" data-drive-path=\"" + esc(path) + "\" data-drive-dir=\"" + (it.isDir ? "1" : "0") + "\"><span>" + (it.isDir ? "Folder" : "File") + "</span><span>" + highlight(it.name || path, driveQuery) + "</span><span>" + (it.isDir ? "" : fmtBytes(it.size || 0)) + "</span></button>";
    }).join("");
  }

  if ($("inpDriveSearch")) {
    $("inpDriveSearch").addEventListener("input", function () {
      driveQuery = ($("inpDriveSearch").value || "").trim();
      if (latestState) renderDriveBrowser(latestState);
    });
  }

  function loadDrive(path) {
    driveBrowsePath = path || "";
    api("POST", "/api/drive/list", { path: driveBrowsePath }).then(pollState);
  }

  if ($("btnBackupCancel")) {
    $("btnBackupCancel").addEventListener("click", function () {
      api("POST", "/api/backup/cancel", {}).then(pollState);
    });
  }
  if ($("btnBakBrowse")) {
    $("btnBakBrowse").addEventListener("click", function () {
      api("POST", "/api/browse/folder", {}).then(function (res) {
        if (res && res.path && $("bakLocal")) $("bakLocal").value = res.path;
      });
    });
  }
  if ($("btnClearCache")) {
    $("btnClearCache").addEventListener("click", function () {
      api("POST", "/api/drive/cache/clear", {}).then(function (res) {
        if (res && res.error) setLibraryCallout("mountNote", res.error, true);
        pollState();
      });
    });
  }
  if ($("btnDriveRefresh")) $("btnDriveRefresh").addEventListener("click", function () { loadDrive(driveBrowsePath); });
  if ($("btnDriveUp")) $("btnDriveUp").addEventListener("click", function () {
    var parts = (driveBrowsePath || "").split("/").filter(Boolean);
    parts.pop();
    loadDrive(parts.join("/"));
  });
  if ($("btnDriveUseDownload")) $("btnDriveUseDownload").addEventListener("click", function () {
    if ($("bakRemote")) $("bakRemote").value = driveBrowsePath;
  });
  if ($("btnDriveUseMount")) $("btnDriveUseMount").addEventListener("click", function () {
    if ($("mountRemote")) $("mountRemote").value = driveBrowsePath;
  });
  if ($("driveList")) {
    $("driveList").addEventListener("click", function (ev) {
      var row = ev.target.closest ? ev.target.closest("[data-drive-path]") : null;
      if (!row) return;
      var path = row.getAttribute("data-drive-path") || "";
      if (row.getAttribute("data-drive-dir") === "1") loadDrive(path);
      else {
        var localPath = $("bakLocal") ? $("bakLocal").value.trim() : "";
        api("POST", "/api/drive/download-file", { remotePath: path, localPath: localPath }).then(function (res) {
          if (res && res.error) setLibraryCallout("bakNote", res.error, true);
          pollState();
        });
      }
    });
  }

  if ($("btnBackup")) {
    $("btnBackup").addEventListener("click", function () {
      var remotePath = $("bakRemote").value.trim();
      var localPath = $("bakLocal").value.trim();
      if (!remotePath || !localPath) {
        libraryLocalOverride.bakNote = "Enter the Drive folder and the folder on this PC.";
        libraryLocalOverride.bakBad = true;
        libraryLocalOverride.bakAt = Date.now();
        setLibraryCallout("bakNote", libraryLocalOverride.bakNote, true);
        setChip("bakStateChip", "Input needed", "accent");
        return;
      }
      flashButton($("btnBackup"), "Starting");
      setChip("bakStateChip", "Downloading", "cool");
      libraryLocalOverride.bakNote = "Starting the download.";
      libraryLocalOverride.bakBad = false;
      libraryLocalOverride.bakAt = Date.now();
      setLibraryCallout("bakNote", "Starting the download.", false);
      postAny("/api/backup/start", "http://127.0.0.1:48221/backup", { remotePath: remotePath, localPath: localPath }).then(function (res) {
        var isErr = !!(res && res.ok === false && res.error);
        var msg = isErr ? res.error : ((res && res.status) || "Download started. Same-size files already in that folder are skipped.");
        libraryLocalOverride.bakNote = msg;
        libraryLocalOverride.bakBad = isErr;
        libraryLocalOverride.bakAt = Date.now();
        setChip("bakStateChip", isErr ? "Stopped" : "Downloading", isErr ? "bad" : "cool");
        setLibraryCallout("bakNote", msg, isErr);
        pollState();
      }).catch(function () {
        libraryLocalOverride.bakNote = "The download service is not running in this copy of DriveSync.";
        libraryLocalOverride.bakBad = true;
        libraryLocalOverride.bakAt = Date.now();
        setChip("bakStateChip", "Unavailable", "bad");
        setLibraryCallout("bakNote", libraryLocalOverride.bakNote, true);
      });
    });
  }

  function mountCall(enabled) {
    var letter = ($("mountLetter").value || "G").trim().toUpperCase();
    $("mountLetter").value = letter;
    if ($("btnMountOn")) $("btnMountOn").disabled = true;
    if ($("btnMountOff")) $("btnMountOff").disabled = true;
    postAny("/api/drive/mount", "http://127.0.0.1:48221/mount", {
      enabled: enabled,
      letter: letter,
      remotePath: $("mountRemote").value.trim()
    }).then(function (res) {
      var hasErr = !!(res && (res.ok === false || res.error));
      if (hasErr) {
        var msg = res.error || "Drive letter could not start.";
        libraryLocalOverride.mountNote = msg;
        libraryLocalOverride.mountBad = true;
        libraryLocalOverride.mountAt = Date.now();
        setChip("mountStateChip", msg.indexOf("WinFsp") >= 0 ? "WinFsp needed" : "Error", "bad");
        setLibraryCallout("mountNote", msg, true);
        pollState();
        return;
      }
      var okMsg = (res && res.status) || (enabled ? ("Drive letter " + letter + ": is active.") : ("Drive letter " + letter + ": is off."));
      dirty.mount = false;
      libraryLocalOverride.mountNote = okMsg;
      libraryLocalOverride.mountBad = false;
      libraryLocalOverride.mountAt = Date.now();
      setChip("mountStateChip", enabled ? ("Active " + letter + ":") : "Off", enabled ? "ok" : "");
      setLibraryCallout("mountNote", okMsg, false);
      pollState();
    }).catch(function () {
      libraryLocalOverride.mountNote = "Could not reach the drive letter service. Restart DriveSync and try again.";
      libraryLocalOverride.mountBad = true;
      libraryLocalOverride.mountAt = Date.now();
      setChip("mountStateChip", "Unavailable", "bad");
      setLibraryCallout("mountNote", libraryLocalOverride.mountNote, true);
      pollState();
    });
  }
  if ($("btnMountOn")) $("btnMountOn").addEventListener("click", function () { mountCall(true); });
  if ($("btnMountOff")) $("btnMountOff").addEventListener("click", function () { mountCall(false); });
  if ($("btnMountOpen")) $("btnMountOpen").addEventListener("click", function () {
    api("POST", "/api/drive/open", {}).catch(function () {});
  });
  if ($("mountLetter")) {
    $("mountLetter").addEventListener("input", function () {
      dirty.mount = true;
      $("mountLetter").value = ($("mountLetter").value || "").toUpperCase();
    });
  }
  if ($("mountRemote")) {
    $("mountRemote").addEventListener("input", function () { dirty.mount = true; });
  }
  if ($("chkMountAuto")) {
    $("chkMountAuto").addEventListener("change", function () {
      var letter = ($("mountLetter") ? $("mountLetter").value : "G").trim().toUpperCase();
      var remotePath = ($("mountRemote") ? $("mountRemote").value : "").trim();
      api("POST", "/api/drive/mount-prefs", {
        mountOnLaunch: !!$("chkMountAuto").checked,
        letter: letter,
        remotePath: remotePath
      }).then(function () {
        dirty.mount = false;
        notify("Auto-mount updated", $("chkMountAuto").checked ? ("Drive letter " + (letter || "G") + ": will mount on launch.") : "Auto-mount on launch disabled.");
        pollState();
      });
    });
  }

  $("btnSaveSettings").addEventListener("click", function () {
    var transfers = Number($("numTransfers").value) || 16;
    var chunk = effectiveChunk(transfers, Number($("selChunkSize").value) || 128);
    $("selChunkSize").value = String(chunk);
    var compareVal = $("selCompare") ? $("selCompare").value : "modtime";
    api("POST", "/api/settings/save", {
      mode: "copy",
      transfers: transfers,
      checkers: Number($("numCheckers").value) || 32,
      chunkSizeMb: chunk,
      pacerMinSleepMs: Number($("numPacer").value) || 10,
      tpsLimit: Number($("numTps").value) || 0,
      scheduleEnabled: $("chkHourly").checked,
      autostartEnabled: $("chkAutostart").checked,
      resumeOnLaunch: $("chkResume").checked,
      minAgeMinutes: Number($("numMinAge").value) || 0,
      orderBy: $("selOrder") ? $("selOrder").value : "size,descending",
      compareMode: compareVal,
      bwlimitMb: $("numBwlimit") ? Number($("numBwlimit").value) || 0 : 0,
      quietHours: $("chkQuiet") ? $("chkQuiet").checked : false,
      quietStartHour: $("numQuietStart") ? Number($("numQuietStart").value) || 0 : 22,
      quietEndHour: $("numQuietEnd") ? Number($("numQuietEnd").value) || 0 : 7,
      quietBwlimitMb: $("numQuietCap") ? Number($("numQuietCap").value) || 0 : 1,
      pauseOnMetered: $("chkMetered") ? $("chkMetered").checked : false,
      verboseSkips: true,
      watchFolders: $("chkWatch") ? $("chkWatch").checked : false,
      pipelineFolders: $("chkPipeline") ? $("chkPipeline").checked : false,
      notifyOnComplete: $("chkNotify") ? $("chkNotify").checked : true
    }).then(function () {
      dirty.settings = false;
      flashButton($("btnSaveSettings"), "Saved");
      pollState();
    });
  });

  function pollState() {
    api("GET", "/api/state").then(renderState).catch(function () {});
  }

  function pollLogs() {
    api("GET", "/api/logs?since=" + lastLogId).then(function (data) {
      if (data && data.entries && data.entries.length) {
        data.entries.forEach(function (e) {
          logRows.push(e);
          if (e.id > lastLogId) lastLogId = e.id;
        });
        if (logRows.length > 2000) logRows = logRows.slice(-1500);
        renderLogs();
        renderDropList((latestState && latestState.checkpoint && latestState.checkpoint.failedFiles) || []);
      }
    }).catch(function () {});
  }

  if (location.hash) switchTab(location.hash.replace("#", ""));
  switchActivityTab("history");
  updateCompareHint();
  updateChunkExplain();
  pollState();
  pollLogs();
  setInterval(pollState, 1000);
  setInterval(pollLogs, 1200);
})();
