import init, { Page, referencedFields } from "./pkg/boxselect.js";
import { generateCodeSnippet, renderMarkdown } from "./docs.js";

const SVG_NS = "http://www.w3.org/2000/svg";
const LANG_STORAGE_KEY = "boxselect_lang";

function loadSavedLang() {
  try {
    const v = localStorage.getItem(LANG_STORAGE_KEY);
    if (v === "python" || v === "js" || v === "rust") return v;
  } catch {
    // ignore storage errors
  }
  return "python";
}

const state = {
  mode: "playground",
  lang: loadSavedLang(),
  manifest: [],
  doc: null,
  docEntry: null,
  page: null,
  matchedIndices: [],
  anchorIndices: [],
  bandBbox: null,
  activePresetIdx: -1,
  pinnedIdx: null,
  hoveredIdx: null,
  docsManifest: [],
  docsCache: new Map(),
  activeDocPageId: null,
};

const els = {
  wasmStatus: document.getElementById("wasm-status"),
  brandLink: document.getElementById("brand-link"),
  modeTabs: Array.from(document.querySelectorAll("[data-mode]")),
  playgroundView: document.getElementById("playground-view"),
  docsView: document.getElementById("docs-view"),
  docsNav: document.getElementById("docs-nav"),
  docsContent: document.getElementById("docs-content"),
  docSelect: document.getElementById("doc-select"),
  docMeta: document.getElementById("doc-meta"),
  downloadJson: document.getElementById("download-json"),
  downloadPdf: document.getElementById("download-pdf"),
  selectorInput: document.getElementById("selector-input"),
  matchCount: document.getElementById("match-count"),
  evalTime: document.getElementById("eval-time"),
  errorBanner: document.getElementById("error-banner"),
  errorCode: document.getElementById("error-code"),
  errorMsg: document.getElementById("error-msg"),
  refFields: document.getElementById("ref-fields"),
  presetsList: document.getElementById("presets-list"),
  bandEnabled: document.getElementById("band-enabled"),
  bandControls: document.getElementById("band-controls"),
  bandBboxBadge: document.getElementById("band-bbox-badge"),
  bandDir: document.getElementById("band-dir"),
  bandOverlap: document.getElementById("band-overlap"),
  bandCross: document.getElementById("band-cross"),
  bandSize: document.getElementById("band-size"),
  bandUntil: document.getElementById("band-until"),
  bandInner: document.getElementById("band-inner"),
  bandOffset: document.getElementById("band-offset"),
  bandExpTop: document.getElementById("band-exp-top"),
  bandExpRight: document.getElementById("band-exp-right"),
  bandExpBottom: document.getElementById("band-exp-bottom"),
  bandIncSrc: document.getElementById("band-inc-src"),
  bandIncEnd: document.getElementById("band-inc-end"),
  liveSnippet: document.querySelector("#live-snippet code"),
  copySnippet: document.getElementById("copy-snippet"),
  matchesList: document.getElementById("matches-list"),
  matchesSummary: document.getElementById("matches-summary"),
  toggleAllBoxes: document.getElementById("toggle-all-boxes"),
  toggleIndices: document.getElementById("toggle-indices"),
  zoomSelect: document.getElementById("zoom-select"),
  viewport: document.getElementById("viewport"),
  pageFrame: document.getElementById("page-frame"),
  pdfImg: document.getElementById("pdf-img"),
  pdfSvg: document.getElementById("pdf-svg"),
  inspectorEmpty: document.getElementById("inspector-empty"),
  inspectorContent: document.getElementById("inspector-content"),
  inspIdx: document.getElementById("insp-idx"),
  inspKind: document.getElementById("insp-kind"),
  inspText: document.getElementById("insp-text"),
  inspGrid: document.getElementById("insp-grid"),
  inspUseText: document.getElementById("insp-use-text"),
  inspBandBelow: document.getElementById("insp-band-below"),
  inspUnpin: document.getElementById("insp-unpin"),
};

function formatColorCss(color) {
  if (color == null) return null;
  if (typeof color === "string") return color;
  if (typeof color === "number") {
    const g = Math.round(Math.max(0, Math.min(1, color)) * 255);
    return `rgb(${g}, ${g}, ${g})`;
  }
  if (Array.isArray(color)) {
    if (color.length === 1) {
      const g = color[0] <= 1 ? Math.round(color[0] * 255) : Math.round(color[0]);
      return `rgb(${g}, ${g}, ${g})`;
    }
    if (color.length === 3) {
      const unit = color.every((c) => c >= 0 && c <= 1);
      const [r, g, b] = unit
        ? color.map((c) => Math.round(c * 255))
        : color.map((c) => Math.round(c));
      return `rgb(${r}, ${g}, ${b})`;
    }
    if (color.length === 4) {
      const [c, m, y, k] = color;
      const r = Math.round(255 * (1 - c) * (1 - k));
      const g = Math.round(255 * (1 - m) * (1 - k));
      const b = Math.round(255 * (1 - y) * (1 - k));
      return `rgb(${r}, ${g}, ${b})`;
    }
  }
  return null;
}

function escapeSelectorString(s) {
  return String(s).replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

function flashCopied(btn) {
  const orig = btn.textContent;
  btn.textContent = "Copied";
  setTimeout(() => {
    btn.textContent = orig;
  }, 1200);
}

async function copyText(text, btn) {
  try {
    await navigator.clipboard.writeText(text);
    if (btn) flashCopied(btn);
  } catch {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    ta.remove();
    if (btn) flashCopied(btn);
  }
}

function currentBandConfig() {
  if (!els.bandEnabled.checked) return null;
  const sizeVal = parseFloat(els.bandSize.value);
  const offVal = parseFloat(els.bandOffset.value);
  return {
    direction: els.bandDir.value,
    overlap: els.bandOverlap.value,
    crossSize: els.bandCross.value,
    size: Number.isFinite(sizeVal) ? sizeVal : undefined,
    until: els.bandUntil.value.trim() || undefined,
    inner: els.bandInner.value.trim() || "*",
    offset: Number.isFinite(offVal) && offVal !== 0 ? offVal : 0,
    expandTop: parseFloat(els.bandExpTop.value) || 0,
    expandBottom: parseFloat(els.bandExpBottom.value) || 0,
    expandRight: parseFloat(els.bandExpRight.value) || 0,
    includeSource: els.bandIncSrc.checked,
    includeEndpoint: els.bandIncEnd.checked,
  };
}

function updateLiveSnippet() {
  if (!els.liveSnippet) return;
  const code = generateCodeSnippet(state.lang, {
    docId: state.docEntry ? state.docEntry.id : "page",
    docWidth: state.doc ? state.doc.width : 612,
    docHeight: state.doc ? state.doc.height : 792,
    query: els.selectorInput.value.trim() || "text",
    band: currentBandConfig(),
  });
  els.liveSnippet.textContent = code;
}

function syncLanguageUI() {
  document.querySelectorAll("[data-lang-switch]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.langSwitch === state.lang);
  });
  document.querySelectorAll("[data-code-group]").forEach((group) => {
    const panes = Array.from(group.querySelectorAll("[data-lang-pane]"));
    const match = panes.find((p) => p.dataset.langPane === state.lang) || panes[0];
    panes.forEach((p) => p.classList.toggle("active", p === match));
    group.querySelectorAll("[data-lang-switch]").forEach((btn) => {
      btn.classList.toggle("active", match && btn.dataset.langSwitch === match.dataset.langPane);
    });
  });
  // Only update code text; never reset selector, PDF preview, or SVG highlights.
  updateLiveSnippet();
}

function setLanguage(lang) {
  if (lang !== "python" && lang !== "js" && lang !== "rust") return;
  state.lang = lang;
  try {
    localStorage.setItem(LANG_STORAGE_KEY, lang);
  } catch {
    // ignore storage errors
  }
  syncLanguageUI();
}

function setMode(mode, { updateHash = true } = {}) {
  state.mode = mode === "docs" ? "docs" : "playground";
  els.modeTabs.forEach((tab) => {
    tab.classList.toggle("active", tab.dataset.mode === state.mode);
  });
  els.playgroundView.classList.toggle("hidden", state.mode !== "playground");
  els.docsView.classList.toggle("hidden", state.mode !== "docs");

  if (state.mode === "playground") {
    requestAnimationFrame(applyZoom);
    if (updateHash && window.location.hash !== "#playground") {
      history.replaceState(null, "", "#playground");
    }
  } else {
    const pageId = state.activeDocPageId || (state.docsManifest[0] && state.docsManifest[0].id);
    if (pageId) {
      showDocPage(pageId, { updateHash });
    }
  }
}

function applyZoom() {
  if (!state.doc || state.mode !== "playground") return;
  const mode = els.zoomSelect.value;
  const { width, height } = state.doc;
  if (mode === "fit") {
    const pad = 36;
    const availW = Math.max(240, els.viewport.clientWidth - pad);
    const availH = Math.max(240, els.viewport.clientHeight - pad);
    const scale = Math.min(availW / width, availH / height, 2.2);
    els.pageFrame.style.width = `${Math.round(width * scale)}px`;
  } else {
    const scale = parseFloat(mode) || 1;
    els.pageFrame.style.width = `${Math.round(width * scale)}px`;
  }
}

function showError(err) {
  els.selectorInput.classList.add("has-error");
  els.errorBanner.classList.remove("hidden");
  els.errorCode.textContent = err && err.code ? err.code : "error";
  els.errorMsg.textContent = err && err.message ? err.message : String(err);
}

function clearError() {
  els.selectorInput.classList.remove("has-error");
  els.errorBanner.classList.add("hidden");
}

function renderReferencedFields(query) {
  els.refFields.innerHTML = "";
  if (!query.trim()) {
    const span = document.createElement("span");
    span.className = "field-pill-none";
    span.textContent = "(none)";
    els.refFields.appendChild(span);
    return;
  }
  try {
    const fields = referencedFields(query);
    if (!fields || fields.length === 0) {
      const span = document.createElement("span");
      span.className = "field-pill-none";
      span.textContent = "geometry only";
      els.refFields.appendChild(span);
      return;
    }
    for (const f of fields) {
      const pill = document.createElement("span");
      pill.className = "field-pill";
      pill.textContent = f;
      els.refFields.appendChild(pill);
    }
  } catch {
    const span = document.createElement("span");
    span.className = "field-pill-none";
    span.textContent = "-";
    els.refFields.appendChild(span);
  }
}

function runQuery() {
  updateLiveSnippet();
  if (!state.page || !state.doc) return;
  const query = els.selectorInput.value.trim();
  renderReferencedFields(query);

  if (!query) {
    clearError();
    state.matchedIndices = [];
    state.anchorIndices = [];
    state.bandBbox = null;
    els.bandBboxBadge.classList.add("hidden");
    els.matchCount.textContent = `0 / ${state.doc.elements.length}`;
    els.evalTime.textContent = "0.00 ms";
    renderOverlay();
    renderMatchesList();
    return;
  }

  const t0 = performance.now();
  try {
    const useBand = els.bandEnabled.checked;
    if (!useBand) {
      const hits = Array.from(state.page.selectIndices(query));
      const dt = performance.now() - t0;
      clearError();
      state.matchedIndices = hits;
      state.anchorIndices = [];
      state.bandBbox = null;
      els.bandBboxBadge.classList.add("hidden");
      els.matchCount.textContent = `${hits.length} / ${state.doc.elements.length}`;
      els.evalTime.textContent = `${dt.toFixed(2)} ms`;
    } else {
      const anchors = Array.from(state.page.selectIndices(query));
      const dir = els.bandDir.value;
      const opts = {
        includeSource: els.bandIncSrc.checked,
        includeEndpoint: els.bandIncEnd.checked,
        crossSize: els.bandCross.value,
      };
      const untilStr = els.bandUntil.value.trim();
      if (untilStr) opts.until = untilStr;
      const sizeVal = parseFloat(els.bandSize.value);
      if (Number.isFinite(sizeVal)) opts.size = sizeVal;
      const offVal = parseFloat(els.bandOffset.value);
      if (Number.isFinite(offVal) && offVal !== 0) opts.offset = offVal;

      const anchor = state.page.find(query);
      let band = null;
      if (anchor) {
        try {
          band = anchor[dir](opts);
        } finally {
          anchor.free();
        }
      }
      let hits = [];
      let bbox = null;
      if (band) {
        try {
          const expTop = parseFloat(els.bandExpTop.value) || 0;
          const expBottom = parseFloat(els.bandExpBottom.value) || 0;
          const expRight = parseFloat(els.bandExpRight.value) || 0;
          if (expTop !== 0 || expBottom !== 0 || expRight !== 0) {
            const expanded = band.expand({ top: expTop, bottom: expBottom, left: 0, right: expRight });
            band.free();
            band = expanded;
          }
          bbox = Array.from(band.bbox);
          const innerQuery = els.bandInner.value.trim() || "*";
          hits = Array.from(band.selectIndices(innerQuery, els.bandOverlap.value));
        } finally {
          band.free();
        }
      }
      const dt = performance.now() - t0;
      clearError();
      state.anchorIndices = anchors;
      state.matchedIndices = hits;
      state.bandBbox = bbox;
      if (bbox) {
        els.bandBboxBadge.textContent = `[${bbox.map((v) => v.toFixed(1)).join(", ")}]`;
        els.bandBboxBadge.classList.remove("hidden");
      } else {
        els.bandBboxBadge.textContent = "no anchor";
        els.bandBboxBadge.classList.remove("hidden");
      }
      els.matchCount.textContent = `${hits.length} in region`;
      els.evalTime.textContent = `${dt.toFixed(2)} ms`;
    }
    renderOverlay();
    renderMatchesList();
  } catch (err) {
    showError(err);
  }
}

function makeSvgBox(el, className, idx) {
  const [x0, top, x1, bottom] = el.bbox;
  const isLine = el.kind === "line" && (Math.abs(x1 - x0) < 0.5 || Math.abs(bottom - top) < 0.5);
  let node;
  if (isLine) {
    node = document.createElementNS(SVG_NS, "line");
    node.setAttribute("x1", x0);
    node.setAttribute("y1", top);
    node.setAttribute("x2", x1);
    node.setAttribute("y2", bottom);
  } else {
    node = document.createElementNS(SVG_NS, "rect");
    node.setAttribute("x", x0);
    node.setAttribute("y", top);
    node.setAttribute("width", Math.max(1, x1 - x0));
    node.setAttribute("height", Math.max(1, bottom - top));
  }
  node.setAttribute("class", `${className} kind-${el.kind}`);
  if (idx !== undefined) {
    node.dataset.idx = String(idx);
    node.addEventListener("mouseenter", () => setHovered(idx));
    node.addEventListener("mouseleave", () => setHovered(null));
    node.addEventListener("click", (ev) => {
      ev.stopPropagation();
      setPinned(idx);
    });
  }
  return node;
}

function renderOverlay() {
  const svg = els.pdfSvg;
  svg.innerHTML = "";
  if (!state.doc) return;
  svg.setAttribute("viewBox", `0 0 ${state.doc.width} ${state.doc.height}`);

  const frag = document.createDocumentFragment();
  const showAll = els.toggleAllBoxes.checked;
  const showIdx = els.toggleIndices.checked;

  const baseGroup = document.createElementNS(SVG_NS, "g");
  for (let i = 0; i < state.doc.elements.length; i++) {
    const el = state.doc.elements[i];
    const node = makeSvgBox(el, "box-all", i);
    if (!showAll) {
      node.style.stroke = "transparent";
    }
    baseGroup.appendChild(node);
  }
  frag.appendChild(baseGroup);

  if (state.bandBbox) {
    const [bx0, btop, bx1, bbot] = state.bandBbox;
    const brect = document.createElementNS(SVG_NS, "rect");
    brect.setAttribute("x", bx0);
    brect.setAttribute("y", btop);
    brect.setAttribute("width", Math.max(0.5, bx1 - bx0));
    brect.setAttribute("height", Math.max(0.5, bbot - btop));
    brect.setAttribute("class", "box-band");
    frag.appendChild(brect);

    if (state.anchorIndices.length > 0) {
      const anchorIdx = state.anchorIndices[0];
      frag.appendChild(makeSvgBox(state.doc.elements[anchorIdx], "box-anchor", anchorIdx));
    }
  }

  const hitGroup = document.createElementNS(SVG_NS, "g");
  for (const idx of state.matchedIndices) {
    const el = state.doc.elements[idx];
    hitGroup.appendChild(makeSvgBox(el, "box-hit", idx));
    if (showIdx) {
      const lbl = document.createElementNS(SVG_NS, "text");
      lbl.setAttribute("x", el.bbox[0] + 1);
      lbl.setAttribute("y", Math.max(7, el.bbox[1] - 1));
      lbl.setAttribute("class", "idx-label");
      lbl.textContent = `#${idx}`;
      hitGroup.appendChild(lbl);
    }
  }
  frag.appendChild(hitGroup);

  const focusIdx = state.hoveredIdx ?? state.pinnedIdx;
  if (focusIdx !== null && state.doc.elements[focusIdx]) {
    frag.appendChild(makeSvgBox(state.doc.elements[focusIdx], "box-focus"));
  }

  svg.appendChild(frag);
}

function renderMatchesList() {
  els.matchesList.innerHTML = "";
  if (!state.doc) return;
  if (state.matchedIndices.length === 0) {
    const div = document.createElement("div");
    div.className = "matches-empty";
    div.textContent = "No elements match the current selector.";
    els.matchesList.appendChild(div);
    return;
  }
  const limit = 120;
  const shown = state.matchedIndices.slice(0, limit);
  const frag = document.createDocumentFragment();
  for (const idx of shown) {
    const el = state.doc.elements[idx];
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "match-item" + (state.pinnedIdx === idx ? " active" : "");
    const label = el.text ? el.text : `[${el.bbox.map((v) => Math.round(v)).join(", ")}]`;
    btn.innerHTML = `<span class="match-idx">#${idx}</span><span class="match-kind"></span><span class="match-text"></span>`;
    btn.querySelector(".match-kind").textContent = el.kind;
    btn.querySelector(".match-text").textContent = label;
    btn.addEventListener("mouseenter", () => setHovered(idx));
    btn.addEventListener("mouseleave", () => setHovered(null));
    btn.addEventListener("click", () => setPinned(idx));
    frag.appendChild(btn);
  }
  if (state.matchedIndices.length > limit) {
    const more = document.createElement("div");
    more.className = "matches-empty";
    more.textContent = `Showing first ${limit} of ${state.matchedIndices.length} matches.`;
    frag.appendChild(more);
  }
  els.matchesList.appendChild(frag);
}

function updateInspector() {
  const idx = state.hoveredIdx ?? state.pinnedIdx;
  if (idx === null || !state.doc || !state.doc.elements[idx]) {
    els.inspectorEmpty.classList.remove("hidden");
    els.inspectorContent.classList.add("hidden");
    return;
  }
  const el = state.doc.elements[idx];
  els.inspectorEmpty.classList.add("hidden");
  els.inspectorContent.classList.remove("hidden");
  els.inspIdx.textContent = `#${idx}${state.pinnedIdx === idx ? " (pinned)" : ""}`;
  els.inspKind.textContent = el.kind;
  els.inspText.textContent = el.text != null ? `"${el.text}"` : "";
  els.inspUseText.classList.toggle("hidden", !el.text);
  els.inspUnpin.classList.toggle("hidden", state.pinnedIdx === null);

  const pairs = [
    ["bbox", `[${el.bbox.map((v) => v.toFixed(1)).join(", ")}]`],
    ["w x h", `${(el.bbox[2] - el.bbox[0]).toFixed(1)} x ${(el.bbox[3] - el.bbox[1]).toFixed(1)}`],
  ];
  if (el.font) pairs.push(["font", el.font]);
  if (el.size != null) pairs.push(["size", `${el.size}pt`]);
  if (el.bold != null) pairs.push(["bold", String(el.bold)]);
  if (el.italic != null) pairs.push(["italic", String(el.italic)]);
  if (el.filled != null) pairs.push(["filled", String(el.filled)]);
  if (el.stroked != null) pairs.push(["stroked", String(el.stroked)]);
  const fillColor = el.color ?? el.fill_color;
  if (fillColor != null) pairs.push(["color", JSON.stringify(fillColor), formatColorCss(fillColor)]);
  const strokeColor = el.stroke_color ?? el.stroke;
  if (strokeColor != null) pairs.push(["stroke_color", JSON.stringify(strokeColor), formatColorCss(strokeColor)]);
  if (el.source != null) pairs.push(["source", el.source]);
  if (el.attrs) {
    for (const [k, v] of Object.entries(el.attrs)) {
      pairs.push([k, JSON.stringify(v)]);
    }
  }

  els.inspGrid.innerHTML = "";
  for (const [k, val, swatchCss] of pairs) {
    const span = document.createElement("span");
    span.className = "insp-kv";
    if (swatchCss) {
      const dot = document.createElement("i");
      dot.className = "color-dot";
      dot.style.background = swatchCss;
      span.appendChild(dot);
    }
    const label = document.createTextNode(`${k}: `);
    const b = document.createElement("b");
    b.textContent = val;
    span.appendChild(label);
    span.appendChild(b);
    els.inspGrid.appendChild(span);
  }
}

function setHovered(idx) {
  state.hoveredIdx = idx;
  renderOverlay();
  updateInspector();
}

function setPinned(idx) {
  state.pinnedIdx = state.pinnedIdx === idx ? null : idx;
  renderOverlay();
  renderMatchesList();
  updateInspector();
}

function applyPreset(preset, presetIdx) {
  state.activePresetIdx = presetIdx;
  els.selectorInput.value = preset.query;
  if (preset.band) {
    els.bandEnabled.checked = true;
    els.bandControls.classList.remove("hidden");
    els.bandDir.value = preset.band.direction || "below";
    els.bandOverlap.value = preset.band.overlap || "center";
    els.bandCross.value =
      preset.band.crossSize ||
      (preset.band.direction === "left" || preset.band.direction === "right" ? "element" : "full");
    els.bandSize.value = preset.band.size != null ? String(preset.band.size) : "";
    els.bandUntil.value = preset.band.until || "";
    els.bandInner.value = preset.band.inner || "text";
    els.bandOffset.value = preset.band.offset != null ? String(preset.band.offset) : "0";
    els.bandExpTop.value = preset.band.expandTop != null ? String(preset.band.expandTop) : "0";
    els.bandExpRight.value = preset.band.expandRight != null ? String(preset.band.expandRight) : "0";
    els.bandExpBottom.value = preset.band.expandBottom != null ? String(preset.band.expandBottom) : "0";
    els.bandIncSrc.checked = Boolean(preset.band.includeSource);
    els.bandIncEnd.checked = preset.band.includeEndpoint !== false;
  } else {
    els.bandEnabled.checked = false;
    els.bandControls.classList.add("hidden");
  }
  renderPresets();
  runQuery();
}

function renderPresets() {
  els.presetsList.innerHTML = "";
  if (!state.doc) return;
  state.doc.presets.forEach((pr, idx) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "preset-btn";
    if (pr.band) btn.classList.add("preset-band");
    if (idx === state.activePresetIdx) btn.classList.add("active");
    btn.textContent = pr.label;
    btn.title = pr.query;
    btn.addEventListener("click", () => applyPreset(pr, idx));
    els.presetsList.appendChild(btn);
  });
}

async function loadDocument(entry, { applyDefaultPreset = true } = {}) {
  const resp = await fetch(entry.url);
  if (!resp.ok) throw new Error(`Failed to fetch ${entry.url}: ${resp.status}`);
  const doc = await resp.json();

  if (state.page) {
    state.page.free();
    state.page = null;
  }
  state.doc = doc;
  state.docEntry = entry;
  state.pinnedIdx = null;
  state.hoveredIdx = null;
  state.activePresetIdx = applyDefaultPreset ? 0 : -1;

  els.docSelect.value = entry.id;
  els.downloadJson.href = entry.url;
  els.downloadJson.download = `${entry.id}.json`;
  if (entry.pdf) {
    els.downloadPdf.href = entry.pdf;
    els.downloadPdf.download = `${entry.id}.pdf`;
    els.downloadPdf.classList.remove("hidden");
  } else {
    els.downloadPdf.classList.add("hidden");
  }

  state.page = Page.fromElements(doc.elements, doc.width, doc.height);

  const counts = {};
  for (const el of doc.elements) {
    counts[el.kind] = (counts[el.kind] || 0) + 1;
  }
  const summary = Object.entries(counts)
    .map(([k, n]) => `${n} ${k}`)
    .join(" · ");
  els.docMeta.textContent = `${doc.width}x${doc.height} pt · ${summary} - ${doc.subtitle}`;

  els.pdfImg.src = doc.image;
  applyZoom();

  if (applyDefaultPreset && doc.presets && doc.presets.length > 0) {
    applyPreset(doc.presets[0], 0);
  } else if (applyDefaultPreset) {
    els.selectorInput.value = doc.defaultQuery || "text";
    els.bandEnabled.checked = false;
    els.bandControls.classList.add("hidden");
    renderPresets();
    runQuery();
  } else {
    renderPresets();
  }
  updateInspector();
}

/* ---------------- DOCS VIEW ---------------- */

function renderDocsNav() {
  els.docsNav.innerHTML = "";
  for (const item of state.docsManifest) {
    const wrap = document.createElement("div");
    wrap.className = "docs-nav-group";

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "docs-nav-item" + (state.activeDocPageId === item.id ? " active" : "");
    btn.textContent = item.title;
    btn.addEventListener("click", () => showDocPage(item.id));
    wrap.appendChild(btn);

    const cached = state.docsCache.get(item.id);
    if (state.activeDocPageId === item.id && cached && cached.headings.length > 0) {
      const sub = document.createElement("div");
      sub.className = "docs-subnav";
      for (const h of cached.headings) {
        const a = document.createElement("a");
        a.className = `docs-subnav-link level-${h.level}`;
        a.href = `#docs/${item.id}/${h.id}`;
        a.textContent = h.text;
        a.addEventListener("click", (ev) => {
          ev.preventDefault();
          const target = document.getElementById(h.id);
          if (target) target.scrollIntoView({ behavior: "smooth", block: "start" });
        });
        sub.appendChild(a);
      }
      wrap.appendChild(sub);
    }
    els.docsNav.appendChild(wrap);
  }
}

async function showDocPage(pageId, { anchorId = null, updateHash = true } = {}) {
  const entry = state.docsManifest.find((d) => d.id === pageId) || state.docsManifest[0];
  if (!entry) return;

  state.activeDocPageId = entry.id;
  if (updateHash) {
    const nextHash = anchorId ? `#docs/${entry.id}/${anchorId}` : `#docs/${entry.id}`;
    if (window.location.hash !== nextHash) {
      history.replaceState(null, "", nextHash);
    }
  }

  let rendered = state.docsCache.get(entry.id);
  if (!rendered) {
    const resp = await fetch(entry.file);
    if (!resp.ok) throw new Error(`Failed to fetch ${entry.file}: ${resp.status}`);
    const md = await resp.text();
    rendered = renderMarkdown(md);
    state.docsCache.set(entry.id, rendered);
  }

  els.docsContent.innerHTML = `<div class="docs-article">${rendered.html}</div>`;
  renderDocsNav();
  syncLanguageUI();

  if (anchorId) {
    const target = document.getElementById(anchorId);
    if (target) target.scrollIntoView({ block: "start" });
  } else {
    els.docsContent.scrollTop = 0;
  }
}

async function openInPlaygroundFromDocs(btn) {
  const docId = btn.dataset.tryDoc;
  const query = btn.dataset.tryQuery;
  const dir = btn.dataset.tryDir;
  const until = btn.dataset.tryUntil;
  const inner = btn.dataset.tryInner;

  setMode("playground");

  const entry = state.manifest.find((m) => m.id === docId);
  if (entry && (!state.docEntry || state.docEntry.id !== entry.id)) {
    await loadDocument(entry, { applyDefaultPreset: false });
  }

  if (dir) {
    applyPreset(
      {
        query,
        band: {
          direction: dir,
          until: until || "",
          inner: inner || "text",
          crossSize: dir === "left" || dir === "right" ? "element" : "full",
          includeSource: false,
          includeEndpoint: dir === "right",
        },
      },
      -1
    );
  } else {
    applyPreset({ query }, -1);
  }
}

function handleHashNavigation() {
  const hash = window.location.hash.replace(/^#/, "");
  if (hash.startsWith("docs")) {
    const parts = hash.split("/");
    const pageId = parts[1] || (state.docsManifest[0] && state.docsManifest[0].id);
    const anchorId = parts[2] || null;
    state.mode = "docs";
    els.modeTabs.forEach((tab) => tab.classList.toggle("active", tab.dataset.mode === "docs"));
    els.playgroundView.classList.add("hidden");
    els.docsView.classList.remove("hidden");
    if (pageId) showDocPage(pageId, { anchorId, updateHash: false });
  } else {
    setMode("playground", { updateHash: false });
  }
}

function wireEvents() {
  els.brandLink.addEventListener("click", (ev) => {
    ev.preventDefault();
    setMode("playground");
  });

  els.modeTabs.forEach((tab) => {
    tab.addEventListener("click", () => setMode(tab.dataset.mode));
  });

  // Global delegated handler for all language switches, copy buttons, and Try buttons
  document.addEventListener("click", (ev) => {
    const langBtn = ev.target.closest("[data-lang-switch]");
    if (langBtn) {
      setLanguage(langBtn.dataset.langSwitch);
      return;
    }

    const copyGroupBtn = ev.target.closest("[data-copy-group]");
    if (copyGroupBtn) {
      const group = copyGroupBtn.closest("[data-code-group]");
      const activeCode = group && group.querySelector(".code-pane.active code");
      if (activeCode) copyText(activeCode.textContent, copyGroupBtn);
      return;
    }

    const copySingleBtn = ev.target.closest("[data-copy-single]");
    if (copySingleBtn) {
      const wrap = copySingleBtn.closest(".code-single");
      const code = wrap && wrap.querySelector("code");
      if (code) copyText(code.textContent, copySingleBtn);
      return;
    }

    const tryBtn = ev.target.closest(".try-btn");
    if (tryBtn) {
      openInPlaygroundFromDocs(tryBtn);
    }
  });

  els.copySnippet.addEventListener("click", () => {
    if (els.liveSnippet) copyText(els.liveSnippet.textContent, els.copySnippet);
  });

  window.addEventListener("hashchange", handleHashNavigation);

  els.docSelect.addEventListener("change", () => {
    const entry = state.manifest.find((m) => m.id === els.docSelect.value);
    if (entry) loadDocument(entry);
  });

  els.selectorInput.addEventListener("input", () => {
    state.activePresetIdx = -1;
    renderPresets();
    runQuery();
  });

  els.bandEnabled.addEventListener("change", () => {
    els.bandControls.classList.toggle("hidden", !els.bandEnabled.checked);
    state.activePresetIdx = -1;
    renderPresets();
    runQuery();
  });

  els.bandDir.addEventListener("change", () => {
    els.bandCross.value =
      els.bandDir.value === "left" || els.bandDir.value === "right" ? "element" : "full";
  });

  for (const ctrl of [
    els.bandDir,
    els.bandOverlap,
    els.bandCross,
    els.bandSize,
    els.bandUntil,
    els.bandInner,
    els.bandOffset,
    els.bandExpTop,
    els.bandExpRight,
    els.bandExpBottom,
    els.bandIncSrc,
    els.bandIncEnd,
  ]) {
    ctrl.addEventListener("input", runQuery);
    ctrl.addEventListener("change", runQuery);
  }

  els.toggleAllBoxes.addEventListener("change", renderOverlay);
  els.toggleIndices.addEventListener("change", renderOverlay);
  els.zoomSelect.addEventListener("change", applyZoom);
  window.addEventListener("resize", applyZoom);

  els.pdfSvg.addEventListener("click", () => {
    if (state.pinnedIdx !== null) {
      state.pinnedIdx = null;
      renderOverlay();
      renderMatchesList();
      updateInspector();
    }
  });

  els.inspUseText.addEventListener("click", () => {
    const idx = state.hoveredIdx ?? state.pinnedIdx;
    if (idx == null || !state.doc) return;
    const el = state.doc.elements[idx];
    if (!el || !el.text) return;
    els.bandEnabled.checked = false;
    els.bandControls.classList.add("hidden");
    els.selectorInput.value = `text:contains("${escapeSelectorString(el.text)}")`;
    state.activePresetIdx = -1;
    renderPresets();
    runQuery();
  });

  els.inspBandBelow.addEventListener("click", () => {
    const idx = state.hoveredIdx ?? state.pinnedIdx;
    if (idx == null || !state.doc) return;
    const el = state.doc.elements[idx];
    if (!el) return;
    els.selectorInput.value = `*:nth(${idx})`;
    els.bandEnabled.checked = true;
    els.bandControls.classList.remove("hidden");
    els.bandDir.value = "below";
    els.bandCross.value = "full";
    els.bandSize.value = "160";
    els.bandInner.value = "text";
    state.activePresetIdx = -1;
    renderPresets();
    runQuery();
  });

  els.inspUnpin.addEventListener("click", () => {
    state.pinnedIdx = null;
    renderOverlay();
    renderMatchesList();
    updateInspector();
  });
}

async function boot() {
  wireEvents();
  syncLanguageUI();

  const [wasmResult, samplesResp, docsResp] = await Promise.allSettled([
    (async () => {
      const t0 = performance.now();
      await init();
      return performance.now() - t0;
    })(),
    fetch("samples/manifest.json").then((r) => r.json()),
    fetch("docs/manifest.json").then((r) => r.json()),
  ]);

  if (docsResp.status === "fulfilled") {
    state.docsManifest = docsResp.value;
    renderDocsNav();
  }

  if (wasmResult.status === "fulfilled") {
    els.wasmStatus.textContent = `WASM ready · ${wasmResult.value.toFixed(0)} ms`;
    els.wasmStatus.className = "pill pill-ready";
  } else {
    els.wasmStatus.textContent = "WASM failed";
    els.wasmStatus.className = "pill pill-error";
    showError(wasmResult.reason);
  }

  if (samplesResp.status === "fulfilled") {
    state.manifest = samplesResp.value;
    for (const m of state.manifest) {
      const opt = document.createElement("option");
      opt.value = m.id;
      opt.textContent = `${m.label} (${m.elementCount} boxes)`;
      els.docSelect.appendChild(opt);
    }
    if (state.manifest.length > 0 && wasmResult.status === "fulfilled") {
      await loadDocument(state.manifest[0]);
    }
  }

  handleHashNavigation();
}

boot();
