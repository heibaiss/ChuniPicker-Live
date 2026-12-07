(() => {
  "use strict";

  const el = (id) => document.getElementById(id);
  const banner = el("live-banner");
  const pillGame = el("pill-game");
  const pillSelect = el("pill-select");
  const pillBili = el("pill-bili");
  const queueCount = el("queue-count");
  const historyCount = el("history-count");
  const upcomingCount = el("upcoming-count");
  const historyList = el("history-list");
  const queueList = el("queue-list");
  const queueEmpty = el("queue-empty");
  const currentSong = el("current-song");
  const btnCardStyle = el("btn-card-style");
  const btnMarqueePause = el("btn-marquee-pause");
  const btnAccepting = el("btn-accepting");
  const obsUrlInput = el("obs-url");
  const searchResults = el("search-results");
  const eventLogs = el("event-logs");

  const FALLBACK_JACKET =
    "data:image/svg+xml," +
    encodeURIComponent(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 80"><rect width="80" height="80" fill="#14223a"/><text x="40" y="45" text-anchor="middle" font-size="12" fill="#ffcf28" font-family="sans-serif">CHUNI</text></svg>'
    );

  const PLACEHOLDER_JACKET =
    "data:image/svg+xml," +
    encodeURIComponent(
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 80"><rect width="80" height="80" fill="#64748b"/><text x="40" y="41" text-anchor="middle" dominant-baseline="central" font-size="60" font-weight="900" fill="#ffffff" font-family="Segoe UI, Arial, sans-serif">?</text></svg>'
    );

  const BOX_THEMES = ["box-basic", "box-adv", "box-exp", "box-mas", "box-ult", "box-we"];
  const placeholderBoxes = Array.from({ length: 4 }, () =>
    BOX_THEMES[Math.floor(Math.random() * BOX_THEMES.length)]
  );

  let rulesHydrated = false;
  let biliHydrated = false;
  let bannerDirty = false;
  let latestRules = null;
  let currentCardStyle = "arcade";
  let sseInitialized = false;
  let lastFeedbackSeq = 0;
  let activeFeedback = null;
  let feedbackTimer = null;
  let lastBannerRenderKey = "";
  let lastQueueRenderKey = "";

  function mountMarquee(node, text, speedPx = 46) {
    node.className = `${node.className.replace(/\bis-marquee\b/g, "").trim()} marquee-box`.trim();
    node.dataset.marqueeSpeed = String(speedPx);
    node.textContent = "";
    const track = document.createElement("span");
    track.className = "marquee-track";
    const seg = document.createElement("span");
    seg.className = "marquee-seg";
    seg.textContent = text;
    track.appendChild(seg);
    node.appendChild(track);
  }

  function syncMarqueeBox(box) {
    const track = box.querySelector(".marquee-track");
    const firstSeg = track && track.querySelector(".marquee-seg");
    if (!track || !firstSeg) return;
    box.classList.remove("is-marquee");
    for (const extra of track.querySelectorAll('.marquee-seg[aria-hidden="true"]')) {
      extra.remove();
    }
    const avail = box.clientWidth;
    const fullW = firstSeg.scrollWidth;
    if (avail > 0 && fullW > avail + 1) {
      const clone = firstSeg.cloneNode(true);
      clone.setAttribute("aria-hidden", "true");
      track.appendChild(clone);
      const speedPx = Number(box.dataset.marqueeSpeed || 46);
      const dur = Math.max(6, (fullW + 24) / speedPx);
      box.style.setProperty("--marquee-duration", `${dur.toFixed(2)}s`);
      box.classList.add("is-marquee");
    }
  }

  function refreshAllMarquees() {
    for (const box of document.querySelectorAll(".marquee-box")) {
      syncMarqueeBox(box);
    }
  }

  if (typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver(() => refreshAllMarquees());
    ro.observe(el("upcoming-stage"));
  }

  obsUrlInput.value = `${location.origin}/obs`;

  function notify(msg) {
    banner.hidden = false;
    banner.textContent = msg;
  }

  function readBannerFormState() {
    return {
      banner_enabled: el("banner-enabled").checked,
      banner_text: el("banner-text").value,
      banner_position: el("banner-position").value === "bottom" ? "bottom" : "top",
      banner_align: el("banner-align").value || "center",
      banner_offset_x: Number(el("banner-offset-x").value || 0),
      banner_offset_y: Number(el("banner-offset-y").value || 0),
    };
  }

  function handleFeedbackUpdate(fb, isFromSse) {
    if (!isFromSse) return;
    if (!sseInitialized) {
      sseInitialized = true;
      if (fb && typeof fb.seq === "number") {
        lastFeedbackSeq = fb.seq;
        const ageMs = Date.now() - Number(fb.ts_ms || 0);
        if (ageMs > -5000 && ageMs < 6000) {
          showFeedback(fb, Math.max(2500, 6000 - Math.max(0, ageMs)));
        }
      } else {
        lastFeedbackSeq = 0;
      }
      return;
    }
    if (fb && typeof fb.seq === "number" && fb.seq !== lastFeedbackSeq) {
      lastFeedbackSeq = fb.seq;
      const dur = Math.max(6000, Math.min(12000, String(fb.message || "").length * 220));
      showFeedback(fb, dur);
    }
  }

  function showFeedback(fb, durationMs) {
    activeFeedback = fb;
    if (feedbackTimer) {
      clearTimeout(feedbackTimer);
    }
    feedbackTimer = setTimeout(() => {
      activeFeedback = null;
      feedbackTimer = null;
      renderBannerPreview(bannerDirty ? readBannerFormState() : (latestRules || {}));
      requestAnimationFrame(refreshAllMarquees);
    }, durationMs);
  }

  function renderBannerPreview(cfg) {
    const stage = el("upcoming-stage");
    const box = el("preview-banner");
    const pos = cfg && cfg.banner_position === "bottom" ? "bottom" : "top";
    const text = (cfg && typeof cfg.banner_text === "string" ? cfg.banner_text : "").trim();
    const rulesEnabled = Boolean(cfg && cfg.banner_enabled) && text.length > 0;
    const showingFb = Boolean(activeFeedback);
    const enabled = showingFb || rulesEnabled;
    const align =
      cfg && (cfg.banner_align === "left" || cfg.banner_align === "right")
        ? cfg.banner_align
        : "center";
    const ox = Number((cfg && cfg.banner_offset_x) || 0);
    const oy = Number((cfg && cfg.banner_offset_y) || 0);
    const kind = showingFb ? (activeFeedback.ok ? "ok" : "err") : "rules";
    const contentKey = showingFb ? `${activeFeedback.seq}:${activeFeedback.message}` : text;
    const renderKey = `${enabled}|${pos}|${align}|${ox}|${oy}|${kind}|${contentKey}`;

    stage.dataset.bannerPos = pos;
    box.hidden = !enabled;
    if (!enabled) {
      if (lastBannerRenderKey !== renderKey) {
        lastBannerRenderKey = renderKey;
        box.className = "rules-banner";
        box.textContent = "";
      }
      return;
    }

    box.style.setProperty("--banner-x", `${Number.isFinite(ox) ? ox : 0}px`);
    box.style.setProperty("--banner-y", `${Number.isFinite(oy) ? oy : 0}px`);

    if (lastBannerRenderKey === renderKey) {
      return;
    }
    lastBannerRenderKey = renderKey;

    box.className =
      "rules-banner" +
      (showingFb ? (activeFeedback.ok ? " is-feedback-ok" : " is-feedback-err") : "");
    box.textContent = "";

    if (showingFb) {
      const row = document.createElement("div");
      row.className = "banner-feedback-row";
      const msgBox = document.createElement("div");
      msgBox.className = "banner-fb-msg";
      mountMarquee(msgBox, activeFeedback.message || "", 46);
      if (activeFeedback.ok) {
        const pill = document.createElement("span");
        pill.className = "banner-fb-pill";
        pill.textContent = "点歌成功";
        row.append(pill, msgBox);
      } else {
        row.append(msgBox);
      }
      box.appendChild(row);
    } else {
      const linesWrap = document.createElement("div");
      linesWrap.className = "banner-lines";
      for (const line of text.split(/\r?\n/)) {
        const lineEl = document.createElement("div");
        lineEl.className = "banner-line";
        lineEl.style.textAlign = align;
        mountMarquee(lineEl, line, 44);
        linesWrap.appendChild(lineEl);
      }
      box.appendChild(linesWrap);
    }
    requestAnimationFrame(refreshAllMarquees);
  }

  function updateBannerOffsetLabels() {
    el("banner-offset-x-val").textContent = `${el("banner-offset-x").value}px`;
    el("banner-offset-y-val").textContent = `${el("banner-offset-y").value}px`;
  }

  function syncBiliFormUI(expandOpenLive = false) {
    const mode = el("bili-mode").value;
    const keyType = el("bili-blc-key-type").value;

    const manualGroup = el("bili-manual-group");
    if (manualGroup) {
      manualGroup.hidden = mode !== "manual";
    }
    el("bili-direct-group").hidden = mode !== "direct";
    el("bili-blc-group").hidden = mode !== "blc";
    el("bili-blc-auth-row").hidden = keyType !== "auth_code";
    el("bili-blc-room-row").hidden = keyType !== "room_id";

    const openliveDetails = el("bili-openlive-details");
    if (openliveDetails) {
      const isOpenLive = mode === "openlive";
      openliveDetails.hidden = !isOpenLive;
      if (isOpenLive && expandOpenLive) {
        openliveDetails.open = true;
      }
    }
  }

  async function postJson(url, body = {}) {
    const resp = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    return resp.json();
  }

  function assetForBox(boxClass) {
    switch (boxClass) {
      case "box-adv": return "/api/asset/card-adv.png";
      case "box-exp": return "/api/asset/card-exp.png";
      case "box-mas": return "/api/asset/card-mas.png";
      case "box-ult": return "/api/asset/card-ult.png";
      case "box-we": return "/api/asset/card-we.png";
      default: return "/api/asset/card-basic.png";
    }
  }

  function createLevelBox(lvStr) {
    const box = document.createElement("div");
    box.className = "chuni-level-box";

    const lbl = document.createElement("span");
    lbl.className = "chuni-level-lbl";
    lbl.textContent = "LEVEL";

    const num = document.createElement("span");
    num.className = "chuni-level-num";

    const val = document.createElement("span");
    val.className = "chuni-level-val";
    const text = String(lvStr);
    if (text.endsWith("+")) {
      val.append(document.createTextNode(text.slice(0, -1)));
      const sup = document.createElement("sup");
      sup.className = "chuni-level-plus";
      sup.textContent = "+";
      val.append(sup);
    } else {
      val.textContent = text;
    }
    num.append(val);
    box.append(lbl, num);
    return box;
  }

  function applyCardStyle(style) {
    currentCardStyle = style === "flat" ? "flat" : "arcade";
    document.documentElement.dataset.cardStyle = currentCardStyle;
    btnCardStyle.textContent = currentCardStyle === "flat" ? "切换街机风格" : "切换扁平风格";
    el("rule-card-style").value = currentCardStyle;
  }

  function renderSnapshot(snap, hydrateForms = true, isFromSse = false) {
    latestRules = snap.rules;
    applyCardStyle((snap.rules && snap.rules.card_style) || "arcade");
    handleFeedbackUpdate(snap.last_feedback || null, isFromSse);

    if (snap.game.connected) {
      pillGame.className = "pill is-ok";
      pillGame.textContent = `曲库 ${snap.game.song_count} 首`;
    } else {
      pillGame.className = "pill is-off";
      pillGame.textContent = "游戏未连接";
    }

    if (snap.game.connected && snap.game.in_select) {
      pillSelect.className = "pill is-ok";
      pillSelect.textContent = snap.game.cur_song_title
        ? `选歌中：${snap.game.cur_song_title}`
        : "选歌界面就绪";
    } else {
      pillSelect.className = "pill is-warn";
      pillSelect.textContent = "不在选歌界面";
    }

    if (snap.bili.state === "connected") {
      pillBili.className = "pill is-ok";
      if (snap.bili.source === "direct") {
        pillBili.textContent = `B站直连 ${snap.bili.room_id}（${snap.bili.anchor_name}）`;
      } else if (snap.bili.source === "blc") {
        pillBili.textContent = `BLCdanmu：${snap.bili.anchor_name}`;
      } else {
        pillBili.textContent = `B站直播间 ${snap.bili.room_id}（${snap.bili.anchor_name}）`;
      }
    } else if (snap.bili.state === "connecting") {
      pillBili.className = "pill is-warn";
      pillBili.textContent = "B站连接中...";
    } else if (snap.bili.state === "error") {
      pillBili.className = "pill is-warn";
      pillBili.textContent = `B站异常：${snap.bili.message}`;
    } else {
      pillBili.className = "pill is-off";
      pillBili.textContent = "B站：仅本地/手动模式";
    }

    btnAccepting.setAttribute("aria-pressed", snap.accepting ? "true" : "false");
    btnAccepting.textContent = snap.accepting ? "暂停接歌" : "恢复接歌";

    if (snap.current) {
      const diffTxt = snap.current.diff_label
        ? ` [${snap.current.diff_label}${snap.current.box_level ? ` ${snap.current.box_level}` : ""}]`
        : "";
      currentSong.textContent = `${snap.current.title}${diffTxt} · 点歌：${snap.current.requester_name}`;
    } else {
      currentSong.textContent = "暂无";
    }

    const hist = snap.history || [];
    const upcoming = snap.queue || [];
    const maxHist = snap.rules.max_history_len ?? 4;
    const maxQ = snap.rules.max_queue_len ?? 4;
    queueCount.textContent =
      maxQ > 0 ? `${hist.length + upcoming.length}/${maxHist + maxQ}` : `${hist.length + upcoming.length}`;
    historyCount.textContent = `${hist.length} / ${maxHist}`;
    upcomingCount.textContent = maxQ > 0 ? `${upcoming.length} / ${maxQ}` : `${upcoming.length} / 不限`;

    historyList.innerHTML = "";
    for (const h of hist) {
      const li = document.createElement("li");
      li.className = "history-chip";
      const t = document.createElement("span");
      t.className = "history-chip-title";
      const hDiff = h.diff_label ? ` [${h.diff_label}]` : "";
      t.textContent = `${h.title}${hDiff}`;
      const u = document.createElement("span");
      u.className = "history-chip-req";
      u.textContent = h.requester_name;
      li.append(t, u);
      historyList.appendChild(li);
    }

    const queueKey = JSON.stringify(
      upcoming.slice(0, 4).map((it) => [it.uid, it.music_id, it.title, it.requester_name, it.difficulty, it.box_class, it.box_level, it.is_sc, it.sc_price])
    );
    queueEmpty.hidden = true;

    if (queueKey !== lastQueueRenderKey) {
      lastQueueRenderKey = queueKey;
      queueList.innerHTML = "";

      for (let i = 0; i < 4; i++) {
        const item = upcoming[i] || null;
        const isPlaceholder = !item;
        const boxCls = isPlaceholder ? placeholderBoxes[i] : (item.box_class || "box-mas");
        const card = document.createElement("article");
        card.className =
          `chuni-card ${boxCls}` +
          (isPlaceholder ? " is-placeholder" : "") +
          (item && item.is_sc ? " is-sc" : "");

        const stage = document.createElement("div");
        stage.className = "chuni-stage";
        stage.style.backgroundImage = `url("${assetForBox(boxCls)}")`;

        const img = document.createElement("img");
        img.className = "chuni-jacket";
        if (isPlaceholder) {
          img.alt = "等待点歌";
          img.src = PLACEHOLDER_JACKET;
        } else {
          img.alt = item.title;
          img.src = `/api/jacket/${item.music_id}`;
          img.onerror = () => {
            img.onerror = null;
            img.src = FALLBACK_JACKET;
          };
        }
        stage.appendChild(img);

        const lv = isPlaceholder ? "?" : item.box_level;
        if (lv) {
          stage.appendChild(createLevelBox(lv));
        }

        if (item && item.is_sc) {
          const sc = document.createElement("span");
          sc.className = "chuni-sc-badge";
          sc.textContent = `SC ¥${item.sc_price}`;
          stage.appendChild(sc);
        }

        const body = document.createElement("div");
        body.className = "chuni-card-body";

        const title = document.createElement("div");
        title.className = "chuni-song-title";
        mountMarquee(title, isPlaceholder ? "???" : item.title, 44);

        const req = document.createElement("div");
        req.className = "chuni-requester";
        mountMarquee(req, isPlaceholder ? "等待点歌" : `点歌：${item.requester_name}`, 40);

        body.append(title, req);
        card.append(stage, body);

        if (item) {
          const actions = document.createElement("div");
          actions.className = "chuni-card-actions";

          if (Array.isArray(item.available_diffs) && item.available_diffs.length > 0) {
            const diffSel = document.createElement("select");
            diffSel.className = "diff-select";
            diffSel.setAttribute("aria-label", `切换 ${item.title} 难度`);
            for (const optInfo of item.available_diffs) {
              const opt = document.createElement("option");
              opt.value = optInfo.key;
              opt.textContent = optInfo.lv ? `${optInfo.label} ${optInfo.lv}` : optInfo.label;
              diffSel.appendChild(opt);
            }
            diffSel.value = item.difficulty || item.available_diffs[item.available_diffs.length - 1].key;
            diffSel.addEventListener("change", async () => {
              const res = await postJson(`/api/queue/difficulty/${item.uid}`, {
                difficulty: diffSel.value,
              });
              const diffText =
                res.ok && res.item
                  ? (res.item.box_level ? `${res.item.diff_label} ${res.item.box_level}` : res.item.diff_label)
                  : "";
              notify(
                res.ok
                  ? `已将「${item.title}」切换为 ${diffText}`
                  : `切换失败：${res.message}`
              );
            });
            actions.appendChild(diffSel);
          }

          const btnJump = document.createElement("button");
          btnJump.type = "button";
          btnJump.className = "btn btn-primary btn-sm";
          btnJump.textContent = "跳歌";
          btnJump.addEventListener("click", async () => {
            const res = await postJson(`/api/queue/jump/${item.uid}`);
            notify(res.message || (res.ok ? "跳歌成功" : "跳歌失败，队列已保留"));
          });

          const btnTop = document.createElement("button");
          btnTop.type = "button";
          btnTop.className = "btn btn-secondary btn-sm";
          btnTop.textContent = "置顶";
          btnTop.addEventListener("click", () => postJson(`/api/queue/top/${item.uid}`));

          const btnDel = document.createElement("button");
          btnDel.type = "button";
          btnDel.className = "btn btn-danger btn-sm";
          btnDel.textContent = "移除";
          btnDel.addEventListener("click", () => postJson(`/api/queue/remove/${item.uid}`));

          actions.append(btnJump, btnTop, btnDel);
          card.appendChild(actions);
        }

        queueList.appendChild(card);
      }
      requestAnimationFrame(refreshAllMarquees);
    }

    eventLogs.innerHTML = "";
    for (const ev of snap.events) {
      const li = document.createElement("li");
      li.className = `log-item is-${ev.level}`;
      li.textContent = `[${ev.ts}] [${ev.user}] ${ev.message}`;
      eventLogs.appendChild(li);
    }

    if (hydrateForms && !bannerDirty && snap.rules) {
      el("banner-enabled").checked = snap.rules.banner_enabled !== false;
      el("banner-text").value = snap.rules.banner_text || "";
      el("banner-position").value = snap.rules.banner_position === "bottom" ? "bottom" : "top";
      el("banner-align").value =
        snap.rules.banner_align === "left" || snap.rules.banner_align === "right"
          ? snap.rules.banner_align
          : "center";
      el("banner-offset-x").value = String(snap.rules.banner_offset_x ?? 0);
      el("banner-offset-y").value = String(snap.rules.banner_offset_y ?? 0);
      updateBannerOffsetLabels();
      renderBannerPreview(snap.rules);
    } else if (bannerDirty) {
      renderBannerPreview(readBannerFormState());
    }

    if (hydrateForms && !rulesHydrated) {
      rulesHydrated = true;
      el("rule-prefixes").value = (snap.rules.prefixes || []).join(", ");
      el("rule-max-q").value = String(snap.rules.max_queue_len);
      el("rule-max-hist").value = String(snap.rules.max_history_len ?? 4);
      el("rule-max-user").value = String(snap.rules.max_per_user);
      el("rule-cd").value = String(snap.rules.user_cooldown_secs ?? 30);
      el("rule-global-cd").value = String(snap.rules.global_cooldown_secs ?? 0);
      el("rule-guard").value = String(snap.rules.min_guard_level);
      el("rule-medal-lv").value = String(snap.rules.min_medal_level);
      el("rule-card-style").value = snap.rules.card_style === "flat" ? "flat" : "arcade";
      el("rule-strict").checked = snap.rules.strict_match !== false;
      el("rule-hotkeys").checked = snap.rules.enable_global_hotkeys !== false;
      el("rule-req-medal").checked = Boolean(snap.rules.require_medal);
      el("rule-dedup").checked = Boolean(snap.rules.dedup_in_queue);
      el("rule-sc-prio").checked = Boolean(snap.rules.sc_priority);
      el("rule-auto-jump").checked = Boolean(snap.rules.auto_jump_on_select);
    }

    if (hydrateForms && !biliHydrated) {
      biliHydrated = true;
      const bc = snap.bili_config || {};
      el("bili-mode").value = bc.mode || "manual";
      const roomStr = bc.room_id ? String(bc.room_id) : "";
      el("bili-room-id").value = roomStr;
      el("bili-blc-room-id").value = roomStr;
      el("bili-blc-url").value = bc.blc_url || "http://127.0.0.1:12450";
      el("bili-blc-key-type").value = bc.blc_key_type || "auth_code";
      el("bili-clear-cookie-row").hidden = !bc.has_cookie;
      el("bili-clear-cookie").checked = false;
      el("bili-cookie").placeholder = bc.has_cookie
        ? "已保存 Cookie，留空保持不变"
        : "可选，留空则游客连接";
      el("bili-api-base").value = bc.api_base || "https://live-open.biliapi.com";
      el("bili-ak-id").value = bc.access_key_id || "";
      el("bili-ak-sec").placeholder = bc.has_secret ? "已保存 Secret，留空保持不变" : "";
      el("bili-app-id").value = bc.app_id ? String(bc.app_id) : "";
      const codeHint = bc.has_auth_code ? "已保存身份码，留空保持不变" : "";
      if (codeHint) {
        el("bili-code").placeholder = codeHint;
        el("bili-blc-auth-code").placeholder = codeHint;
      }
      el("bili-sc").checked = Boolean(bc.enable_super_chat);
      syncBiliFormUI(false);
    }
  }

  let currentAccepting = true;
  btnAccepting.addEventListener("click", async () => {
    const res = await postJson("/api/queue/accepting", { accepting: !currentAccepting });
    if (res.ok) {
      currentAccepting = res.accepting;
      notify(res.accepting ? "已恢复接受弹幕点歌" : "已暂停接受弹幕点歌");
    }
  });

  btnCardStyle.addEventListener("click", async () => {
    const next = currentCardStyle === "flat" ? "arcade" : "flat";
    const res = await postJson("/api/card-style", { style: next });
    if (res.ok) {
      applyCardStyle(res.card_style);
      notify(res.card_style === "flat" ? "已切换为 ChuniPicker 扁平风格" : "已切换为游戏街机风格");
    }
  });

  btnMarqueePause.addEventListener("click", () => {
    const paused = document.documentElement.dataset.marqueePaused === "1";
    document.documentElement.dataset.marqueePaused = paused ? "0" : "1";
    btnMarqueePause.textContent = paused ? "暂停滚动" : "恢复滚动";
  });

  async function triggerPrev() {
    const res = await postJson("/api/queue/prev");
    notify(res.message || (res.ok ? "已回到上一首" : "无上一首历史记录"));
  }

  async function triggerNext() {
    const res = await postJson("/api/queue/next");
    notify(res.message || (res.ok ? "已切下一首" : "切歌失败，待播队列已保留"));
  }

  el("btn-prev").addEventListener("click", triggerPrev);
  el("btn-next").addEventListener("click", triggerNext);

  document.addEventListener("keydown", (ev) => {
    if (ev.isComposing) return;
    const tag = document.activeElement ? document.activeElement.tagName : "";
    const editable = document.activeElement && document.activeElement.isContentEditable;
    if (editable || tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
      return;
    }
    if (ev.key === "PageUp") {
      ev.preventDefault();
      triggerPrev();
    } else if (ev.key === "PageDown") {
      ev.preventDefault();
      triggerNext();
    }
  });

  el("btn-retry").addEventListener("click", async () => {
    const res = await postJson("/api/queue/retry");
    notify(res.message || (res.ok ? "已重试跳歌" : "重试失败"));
  });

  el("btn-clear").addEventListener("click", async () => {
    await postJson("/api/queue/clear");
    notify("已清空待播队列");
  });

  el("btn-reload-catalog").addEventListener("click", async () => {
    const res = await postJson("/api/catalog/reload");
    notify(res.ok ? `已同步曲库 ${res.count} 首` : `同步失败：${res.message}`);
  });

  el("btn-copy-obs").addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(obsUrlInput.value);
      notify("已复制 OBS 歌单地址");
    } catch (_) {
      obsUrlInput.focus();
      obsUrlInput.select();
      try {
        if (document.execCommand("copy")) {
          notify("已复制 OBS 歌单地址");
        }
      } catch (_) {}
    }
  });

  const searchInput = el("song-search-input");
  searchInput.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && ev.isComposing) {
      ev.preventDefault();
    }
  });

  const SEARCH_DIFF_DEFS = [
    ["basic", "BASIC", ""],
    ["advanced", "ADV", ""],
    ["expert", "EXP", ""],
    ["master", "MAS", ""],
    ["ultima", "ULT", ""],
    ["worldsend", "WE", "WE"],
  ];

  el("search-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const q = searchInput.value.trim();
    const resp = await fetch(`/api/search?q=${encodeURIComponent(q)}&limit=12`);
    const hits = await resp.json();
    searchResults.innerHTML = "";
    for (const h of hits) {
      const li = document.createElement("li");
      li.className = "search-row";
      const span = document.createElement("span");
      const weSuffix = h.song.we
        ? ` [WE${h.song.weTag ? ` ${h.song.weTag}` : ""}]`
        : "";
      span.textContent = `#${h.song.id} ${h.song.title}${weSuffix}`;

      const controls = document.createElement("div");
      controls.className = "search-row-controls";

      const diffSel = document.createElement("select");
      diffSel.className = "search-diff-select";
      diffSel.setAttribute("aria-label", `选择 ${h.song.title} 难度`);
      const diffsObj = (h.song && h.song.diffs) || {};
      for (const [key, label, fallbackLv] of SEARCH_DIFF_DEFS) {
        const entry = diffsObj[key];
        if (!entry) continue;
        const opt = document.createElement("option");
        opt.value = key;
        const lv = entry.lv || fallbackLv;
        opt.textContent = lv ? `${label} ${lv}` : label;
        diffSel.appendChild(opt);
      }
      if (diffSel.options.length > 0) {
        diffSel.selectedIndex = diffSel.options.length - 1;
        controls.appendChild(diffSel);
      }

      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "btn btn-primary btn-sm";
      btn.textContent = "入队";
      btn.addEventListener("click", async () => {
        const payload = { music_id: h.song.id };
        if (diffSel.options.length > 0 && diffSel.value) {
          payload.difficulty = diffSel.value;
        }
        const res = await postJson("/api/queue/add", payload);
        notify(
          res.ok
            ? `已加入队列：${h.song.title} [${res.item.diff_label}${res.item.box_level ? ` ${res.item.box_level}` : ""}]`
            : res.message
        );
      });
      controls.appendChild(btn);
      li.append(span, controls);
      searchResults.appendChild(li);
    }
  });

  const btnSimSend = el("btn-sim-send");
  const simUname = el("sim-uname");
  const simMsg = el("sim-msg");
  async function sendSimDanmaku() {
    if (!simMsg) return;
    const msg = simMsg.value.trim();
    if (!msg) {
      notify("请输入弹幕内容");
      simMsg.focus();
      return;
    }
    const res = await postJson("/api/sim/danmaku", {
      uname: (simUname ? simUname.value.trim() : "") || "测试观众",
      guard_level: Number(el("sim-guard").value || 0),
      msg,
      is_super_chat: el("sim-sc").checked,
      sc_price: el("sim-sc").checked ? 30 : 0,
    });
    notify(res.reason || (res.accepted ? "模拟点歌已入队" : "模拟弹幕未入队"));
  }
  if (btnSimSend && simMsg) {
    btnSimSend.addEventListener("click", sendSimDanmaku);
    for (const inp of [simUname, simMsg]) {
      if (!inp) continue;
      inp.addEventListener("keydown", (ev) => {
        if (ev.key !== "Enter") return;
        ev.preventDefault();
        if (!ev.isComposing) {
          sendSimDanmaku();
        }
      });
    }
  }

  el("bili-mode").addEventListener("change", () => syncBiliFormUI(true));
  el("bili-blc-key-type").addEventListener("change", () => syncBiliFormUI(false));

  el("bili-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const mode = el("bili-mode").value;
    const keyType = el("bili-blc-key-type").value;
    const rawRoom =
      mode === "blc"
        ? el("bili-blc-room-id").value.trim()
        : el("bili-room-id").value.trim();
    const roomId = rawRoom ? Number(rawRoom) : null;
    const authCode =
      mode === "blc" ? el("bili-blc-auth-code").value : el("bili-code").value;
    const clearCookie = el("bili-clear-cookie").checked;
    const cookieVal = el("bili-cookie").value;

    const res = await postJson("/api/bili/config", {
      mode,
      room_id: Number.isFinite(roomId) ? roomId : null,
      cookie: clearCookie ? null : cookieVal,
      clear_cookie: clearCookie,
      blc_url: el("bili-blc-url").value.trim(),
      blc_key_type: keyType,
      api_base: el("bili-api-base").value.trim(),
      access_key_id: el("bili-ak-id").value.trim(),
      access_key_secret: el("bili-ak-sec").value,
      app_id: Number(el("bili-app-id").value || 0),
      auth_code: authCode,
      enable_super_chat: el("bili-sc").checked,
    });
    if (res.ok) {
      el("bili-cookie").value = "";
      el("bili-clear-cookie").checked = false;
      el("bili-ak-sec").value = "";
      el("bili-code").value = "";
      el("bili-blc-auth-code").value = "";
      biliHydrated = false;
      notify(mode === "manual" ? "已保存为仅本地/手动模式" : "已保存 B 站连接配置并触发重连");
    } else {
      notify(`保存失败：${res.message}`);
    }
  });

  function parseNonNegInt(raw, fallback) {
    const t = String(raw ?? "").trim();
    if (!t) return fallback;
    const n = Number(t);
    return Number.isFinite(n) && n >= 0 ? Math.floor(n) : fallback;
  }

  el("rules-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const prefixes = el("rule-prefixes")
      .value.split(/[,，]/)
      .map((s) => s.trim())
      .filter(Boolean);
    const res = await postJson("/api/rules", {
      prefixes: prefixes.length ? prefixes : ["点歌"],
      max_queue_len: parseNonNegInt(el("rule-max-q").value, 4),
      max_history_len: parseNonNegInt(el("rule-max-hist").value, 4),
      max_per_user: parseNonNegInt(el("rule-max-user").value, 2),
      user_cooldown_secs: parseNonNegInt(el("rule-cd").value, 30),
      global_cooldown_secs: parseNonNegInt(el("rule-global-cd").value, 0),
      dedup_in_queue: el("rule-dedup").checked,
      strict_match: el("rule-strict").checked,
      enable_global_hotkeys: el("rule-hotkeys").checked,
      card_style: el("rule-card-style").value || "arcade",
      min_guard_level: parseNonNegInt(el("rule-guard").value, 0),
      require_medal: el("rule-req-medal").checked,
      min_medal_level: parseNonNegInt(el("rule-medal-lv").value, 0),
      sc_priority: el("rule-sc-prio").checked,
      auto_jump_on_select: el("rule-auto-jump").checked,
      blocked_music_ids: (latestRules && latestRules.blocked_music_ids) || [],
      blocked_users: (latestRules && latestRules.blocked_users) || [],
      banner_enabled: latestRules ? Boolean(latestRules.banner_enabled) : true,
      banner_text: (latestRules && latestRules.banner_text) || "",
      banner_position: (latestRules && latestRules.banner_position) || "top",
      banner_align: (latestRules && latestRules.banner_align) || "center",
      banner_offset_x: (latestRules && latestRules.banner_offset_x) || 0,
      banner_offset_y: (latestRules && latestRules.banner_offset_y) || 0,
    });
    if (res.ok) {
      rulesHydrated = false;
    }
    notify(res.ok ? "点歌规则已保存并生效" : `保存失败：${res.message}`);
  });

  for (const id of [
    "banner-enabled",
    "banner-text",
    "banner-position",
    "banner-align",
    "banner-offset-x",
    "banner-offset-y",
  ]) {
    const evtName = id === "banner-text" || id.startsWith("banner-offset-") ? "input" : "change";
    el(id).addEventListener(evtName, () => {
      bannerDirty = true;
      updateBannerOffsetLabels();
      renderBannerPreview(readBannerFormState());
    });
  }

  el("btn-banner-reset-pos").addEventListener("click", () => {
    el("banner-offset-x").value = "0";
    el("banner-offset-y").value = "0";
    bannerDirty = true;
    updateBannerOffsetLabels();
    renderBannerPreview(readBannerFormState());
  });

  el("banner-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const res = await postJson("/api/banner", readBannerFormState());
    if (res.ok) {
      bannerDirty = false;
      notify("四宫格点歌规则横幅已保存并同步至 OBS");
    } else {
      notify(`保存失败：${res.message}`);
    }
  });

  for (const btn of document.querySelectorAll(".toggle-secret")) {
    btn.addEventListener("click", () => {
      const target = el(btn.dataset.target);
      const show = target.type === "password";
      target.type = show ? "text" : "password";
      btn.setAttribute("aria-pressed", show ? "true" : "false");
      btn.textContent = show ? "隐藏" : "显示";
    });
  }

  renderSnapshot({
    accepting: true,
    current: null,
    history: [],
    queue: [],
    game: { connected: false, in_select: false, song_count: 0 },
    bili: { state: "disabled" },
    rules: { max_queue_len: 4, max_history_len: 4, card_style: "arcade" },
    bili_config: { mode: "manual" },
    events: [],
  }, false, false);

  const sse = new EventSource("/api/events");
  sse.onmessage = (ev) => {
    try {
      const snap = JSON.parse(ev.data);
      currentAccepting = Boolean(snap.accepting);
      renderSnapshot(snap, true, true);
    } catch (_) {}
  };
})();
