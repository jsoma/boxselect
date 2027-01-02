/**
 * Zero-dependency Markdown renderer (with synced Python/JS/Rust code groups and
 * "Try in Playground" buttons) plus live playground code snippet generator.
 */

export const LANGUAGES = [
  { id: "python", label: "Python" },
  { id: "js", label: "JavaScript" },
  { id: "rust", label: "Rust" },
];

const LANG_ALIASES = {
  py: "python",
  python: "python",
  js: "js",
  javascript: "js",
  ts: "js",
  rs: "rust",
  rust: "rust",
};

function escapeHtml(s) {
  return String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function escapeAttr(s) {
  return escapeHtml(s).replace(/'/g, "&#39;");
}

function slugify(text) {
  return text
    .toLowerCase()
    .replace(/`[^`]*`/g, (m) => m.slice(1, -1))
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

function renderInline(text) {
  // Split out inline code spans first so markdown inside backticks stays literal.
  const parts = String(text).split(/(`[^`]+`)/g);
  return parts
    .map((part, idx) => {
      if (idx % 2 === 1) {
        return `<code>${escapeHtml(part.slice(1, -1))}</code>`;
      }
      let s = escapeHtml(part);
      // Links [label](url)
      s = s.replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_m, label, url) => {
        const safeUrl = url.trim();
        const isExternal = /^https?:\/\//i.test(safeUrl);
        const isSampleFile = /^samples\/.+\.(json|pdf)$/i.test(safeUrl);
        const attrs = isExternal
          ? ' target="_blank" rel="noopener noreferrer"'
          : isSampleFile
            ? " download"
            : "";
        return `<a href="${escapeAttr(safeUrl)}"${attrs}>${label}</a>`;
      });
      // Bold **...**
      s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
      // Italic *...*
      s = s.replace(/(^|[^*])\*([^*]+)\*(?!\*)/g, "$1<em>$2</em>");
      return s;
    })
    .join("");
}

function parseTableRow(line) {
  return line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split(/(?<!\\)\|/)
    .map((c) => c.trim().replace(/\\\|/g, "|"));
}

function isTableSeparator(line) {
  return /^\s*\|?(\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?\s*$/.test(line);
}

function renderCodeGroup(blocks) {
  const buttons = blocks
    .map(
      (b) =>
        `<button type="button" class="code-tab-btn" data-lang-switch="${b.lang}">${
          LANGUAGES.find((l) => l.id === b.lang)?.label ?? b.lang
        }</button>`
    )
    .join("");

  const panes = blocks
    .map(
      (b) =>
        `<pre class="code-pane" data-lang-pane="${b.lang}"><code>${escapeHtml(b.code)}</code></pre>`
    )
    .join("");

  return `<div class="code-group" data-code-group>
  <div class="code-group-bar">
    <div class="code-tabs" role="tablist">${buttons}</div>
    <button type="button" class="code-copy-btn" data-copy-group>Copy</button>
  </div>
  ${panes}
</div>`;
}

function renderSingleCode(lang, code) {
  const label = lang || "code";
  return `<div class="code-single">
  <div class="code-group-bar">
    <span class="code-single-lang">${escapeHtml(label)}</span>
    <button type="button" class="code-copy-btn" data-copy-single>Copy</button>
  </div>
  <pre class="code-pane active"><code>${escapeHtml(code)}</code></pre>
</div>`;
}

export function renderMarkdown(md) {
  const lines = String(md).replace(/\r\n/g, "\n").split("\n");
  const tokens = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (!line.trim()) {
      i += 1;
      continue;
    }

    // Try button directives
    const tryMatch = line.match(/^<!--\s*try:\s*([^|]+)\|([^|]+)\|(.+?)\s*-->$/);
    if (tryMatch) {
      tokens.push({
        type: "try",
        docId: tryMatch[1].trim(),
        query: tryMatch[2].trim(),
        label: tryMatch[3].trim(),
      });
      i += 1;
      continue;
    }

    const tryRegionMatch = line.match(
      /^<!--\s*try-region:\s*([^|]+)\|([^|]+)\|([^|]+)\|([^|]*)\|([^|]*)\|(.+?)\s*-->$/
    );
    if (tryRegionMatch) {
      tokens.push({
        type: "try-region",
        docId: tryRegionMatch[1].trim(),
        query: tryRegionMatch[2].trim(),
        direction: tryRegionMatch[3].trim(),
        until: tryRegionMatch[4].trim(),
        inner: tryRegionMatch[5].trim() || "text",
        label: tryRegionMatch[6].trim(),
      });
      i += 1;
      continue;
    }

    // Fenced code block
    const fence = line.match(/^```([a-zA-Z0-9_-]*)\s*$/);
    if (fence) {
      const rawLang = (fence[1] || "").toLowerCase();
      const codeLines = [];
      i += 1;
      while (i < lines.length && !lines[i].startsWith("```")) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      tokens.push({
        type: "code",
        rawLang,
        lang: LANG_ALIASES[rawLang] || null,
        code: codeLines.join("\n"),
      });
      continue;
    }

    // Headings
    const h = line.match(/^(#{1,4})\s+(.+)$/);
    if (h) {
      tokens.push({
        type: "heading",
        level: h[1].length,
        text: h[2].trim(),
      });
      i += 1;
      continue;
    }

    // Tables
    if (line.includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1])) {
      const headers = parseTableRow(line);
      i += 2;
      const rows = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) {
        rows.push(parseTableRow(lines[i]));
        i += 1;
      }
      tokens.push({ type: "table", headers, rows });
      continue;
    }

    // Unordered list
    if (/^\s*-\s+/.test(line)) {
      const items = [];
      while (i < lines.length && /^\s*-\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*-\s+/, "").trim());
        i += 1;
      }
      tokens.push({ type: "ul", items });
      continue;
    }

    // Ordered list
    if (/^\s*\d+\.\s+/.test(line)) {
      const items = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*\d+\.\s+/, "").trim());
        i += 1;
      }
      tokens.push({ type: "ol", items });
      continue;
    }

    // Paragraph
    const para = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^#{1,4}\s/.test(lines[i]) &&
      !lines[i].startsWith("```") &&
      !lines[i].startsWith("<!--") &&
      !/^\s*-\s+/.test(lines[i]) &&
      !/^\s*\d+\.\s+/.test(lines[i]) &&
      !(lines[i].includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1]))
    ) {
      para.push(lines[i].trim());
      i += 1;
    }
    tokens.push({ type: "p", text: para.join(" ") });
  }

  // Group consecutive python/js/rust code tokens into synced multi-language code groups
  const html = [];
  const headings = [];
  let t = 0;
  while (t < tokens.length) {
    const tok = tokens[t];
    if (tok.type === "code" && tok.lang) {
      const group = [tok];
      const seen = new Set([tok.lang]);
      let k = t + 1;
      while (k < tokens.length && tokens[k].type === "code" && tokens[k].lang && !seen.has(tokens[k].lang)) {
        group.push(tokens[k]);
        seen.add(tokens[k].lang);
        k += 1;
      }
      if (group.length > 1) {
        html.push(renderCodeGroup(group));
        t = k;
        continue;
      }
      html.push(renderSingleCode(tok.rawLang, tok.code));
      t += 1;
      continue;
    }

    if (tok.type === "code") {
      html.push(renderSingleCode(tok.rawLang, tok.code));
    } else if (tok.type === "heading") {
      const id = slugify(tok.text);
      if (tok.level === 2 || tok.level === 3) {
        headings.push({ level: tok.level, id, text: tok.text.replace(/`/g, "") });
      }
      html.push(`<h${tok.level} id="${escapeAttr(id)}">${renderInline(tok.text)}</h${tok.level}>`);
    } else if (tok.type === "p") {
      html.push(`<p>${renderInline(tok.text)}</p>`);
    } else if (tok.type === "ul") {
      html.push(`<ul>${tok.items.map((it) => `<li>${renderInline(it)}</li>`).join("")}</ul>`);
    } else if (tok.type === "ol") {
      html.push(`<ol>${tok.items.map((it) => `<li>${renderInline(it)}</li>`).join("")}</ol>`);
    } else if (tok.type === "table") {
      const thead = `<thead><tr>${tok.headers.map((h) => `<th>${renderInline(h)}</th>`).join("")}</tr></thead>`;
      const tbody = `<tbody>${tok.rows
        .map((r) => `<tr>${r.map((c) => `<td>${renderInline(c)}</td>`).join("")}</tr>`)
        .join("")}</tbody>`;
      html.push(`<div class="table-wrap"><table>${thead}${tbody}</table></div>`);
    } else if (tok.type === "try") {
      html.push(
        `<div class="try-row"><button type="button" class="try-btn" data-try-doc="${escapeAttr(
          tok.docId
        )}" data-try-query="${escapeAttr(tok.query)}">${escapeHtml(tok.label)} &rarr;</button></div>`
      );
    } else if (tok.type === "try-region") {
      html.push(
        `<div class="try-row"><button type="button" class="try-btn" data-try-doc="${escapeAttr(
          tok.docId
        )}" data-try-query="${escapeAttr(tok.query)}" data-try-dir="${escapeAttr(
          tok.direction
        )}" data-try-until="${escapeAttr(tok.until)}" data-try-inner="${escapeAttr(
          tok.inner
        )}">${escapeHtml(tok.label)} &rarr;</button></div>`
      );
    }
    t += 1;
  }

  return { html: html.join("\n"), headings };
}

function pyQuote(s) {
  const str = String(s);
  if (!str.includes("'") && !str.includes("\\")) return `'${str}'`;
  if (!str.includes('"') && !str.includes("\\")) return `"${str}"`;
  return JSON.stringify(str);
}

function jsQuote(s) {
  const str = String(s);
  if (!str.includes("'") && !str.includes("\\")) return `'${str}'`;
  return JSON.stringify(str);
}

function rustQuote(s) {
  const str = String(s);
  if (str.includes('"') || str.includes("\\")) {
    if (!str.includes('"#')) return `r#"${str}"#`;
    if (!str.includes('"##')) return `r##"${str}"##`;
  }
  return JSON.stringify(str);
}

function rustOverlap(overlap) {
  if (overlap === "partial") return "Overlap::Partial";
  if (overlap === "full") return "Overlap::Full";
  return "Overlap::Center";
}

function rustCrossSize(cross) {
  return cross === "element" ? "CrossSize::Element" : "CrossSize::Full";
}

/**
 * Generate a copy-pasteable Python, JavaScript/WASM, or Rust snippet reflecting
 * the exact active document, selector, and Region crop settings in the playground.
 */
export function generateCodeSnippet(lang, opts) {
  const docFile = `${opts.docId || "page"}.json`;
  const width = Number.isFinite(opts.docWidth) ? opts.docWidth : 612;
  const height = Number.isFinite(opts.docHeight) ? opts.docHeight : 792;
  const query = opts.query || "text";
  const band = opts.band || null;

  if (lang === "python") {
    const lines = [
      "import json",
      "import boxselect",
      "",
      `with open(${pyQuote(docFile)}) as f:`,
      "    doc = json.load(f)",
      "",
      'page = boxselect.Page(doc["elements"], width=doc["width"], height=doc["height"])',
    ];
    if (!band) {
      lines.push(`matches = page.find_all(${pyQuote(query)})`);
      lines.push('print([m.text for m in matches])');
    } else {
      const kwargs = [];
      if (band.until) kwargs.push(`until=${pyQuote(band.until)}`);
      if (Number.isFinite(band.size)) kwargs.push(`size=${band.size}`);
      const defaultCross = band.direction === "left" || band.direction === "right" ? "element" : "full";
      if (band.crossSize && band.crossSize !== defaultCross) {
        kwargs.push(`cross_size=${pyQuote(band.crossSize)}`);
      }
      if (band.offset) kwargs.push(`offset=${band.offset}`);
      if (band.includeSource) kwargs.push("include_source=True");
      if (band.includeEndpoint === false) kwargs.push("include_endpoint=False");

      lines.push(`anchor = page.find(${pyQuote(query)})`);
      lines.push(`region = anchor.${band.direction}(${kwargs.join(", ")})`);
      const expArgs = [];
      if (band.expandTop) expArgs.push(`top=${band.expandTop}`);
      if (band.expandBottom) expArgs.push(`bottom=${band.expandBottom}`);
      if (band.expandRight) expArgs.push(`right=${band.expandRight}`);
      if (expArgs.length > 0) {
        lines.push(`region = region.expand(${expArgs.join(", ")})`);
      }
      const inner = band.inner || "*";
      const ov = band.overlap && band.overlap !== "center" ? `, overlap=${pyQuote(band.overlap)}` : "";
      lines.push(`matches = region.find_all(${pyQuote(inner)}${ov})`);
      lines.push('print([m.text for m in matches])');
    }
    return lines.join("\n");
  }

  if (lang === "js") {
    const lines = [
      'import { readFileSync } from "node:fs";',
      'import { initSync, Page } from "boxselect";',
      `import doc from "./${docFile}" with { type: "json" };`,
      "",
      "// In a browser/bundler, call `await init()` instead of `initSync(...)`.",
      'initSync({ module: readFileSync(new URL(import.meta.resolve("boxselect/boxselect_bg.wasm"))) });',
      "const page = Page.fromElements(doc.elements, doc.width, doc.height);",
    ];
    if (!band) {
      lines.push(`const matches = page.findAll(${jsQuote(query)});`);
      lines.push("console.log(matches.map((m) => m.text));");
    } else {
      const props = [];
      if (band.until) props.push(`until: ${jsQuote(band.until)}`);
      if (Number.isFinite(band.size)) props.push(`size: ${band.size}`);
      const defaultCross = band.direction === "left" || band.direction === "right" ? "element" : "full";
      if (band.crossSize && band.crossSize !== defaultCross) {
        props.push(`crossSize: ${jsQuote(band.crossSize)}`);
      }
      if (band.offset) props.push(`offset: ${band.offset}`);
      if (band.includeSource) props.push("includeSource: true");
      if (band.includeEndpoint === false) props.push("includeEndpoint: false");
      const optsArg = props.length > 0 ? `{ ${props.join(", ")} }` : "";

      lines.push(`const anchor = page.find(${jsQuote(query)});`);
      lines.push(`let region = anchor?.${band.direction}(${optsArg});`);
      if (band.expandTop || band.expandBottom || band.expandRight) {
        const expParts = [];
        if (band.expandTop) expParts.push(`top: ${band.expandTop}`);
        if (band.expandBottom) expParts.push(`bottom: ${band.expandBottom}`);
        if (band.expandRight) expParts.push(`right: ${band.expandRight}`);
        lines.push(`region = region?.expand({ ${expParts.join(", ")} });`);
      }
      const inner = band.inner || "*";
      const ov = band.overlap && band.overlap !== "center" ? `, ${jsQuote(band.overlap)}` : "";
      lines.push(`const matches = region ? region.findAll(${jsQuote(inner)}${ov}) : [];`);
      lines.push("console.log(matches.map((m) => m.text));");
    }
    return lines.join("\n");
  }

  // Rust
  const imports = band
    ? "use boxselect::{CrossSize, Element, Overlap, Page, RegionOptions, Selector};"
    : "use boxselect::{Element, Page, Selector};";
  const lines = [
    imports,
    "",
    `// Deserialize "elements" from ${docFile} (requires boxselect serde feature)`,
    "let elements: Vec<Element> = serde_json::from_value(doc[\"elements\"].clone())?;",
    `let page = Page::new(elements, Some(${width.toFixed(1)}), Some(${height.toFixed(1)}))?;`,
  ];
  if (!band) {
    lines.push(`let sel = Selector::parse(${rustQuote(query)})?;`);
    lines.push("let indices = page.select_indices(&sel)?;");
  } else {
    lines.push(`let anchor_sel = Selector::parse(${rustQuote(query)})?;`);
    lines.push(`let inner_sel = Selector::parse(${rustQuote(band.inner || "*")})?;`);
    const optLines = [];
    if (band.until) optLines.push(`    until: Some(Selector::parse(${rustQuote(band.until)})?),`);
    if (Number.isFinite(band.size)) optLines.push(`    size: Some(${Number(band.size).toFixed(1)}),`);
    const defaultCross = band.direction === "left" || band.direction === "right" ? "element" : "full";
    if (band.crossSize && band.crossSize !== defaultCross) {
      optLines.push(`    cross_size: Some(${rustCrossSize(band.crossSize)}),`);
    }
    if (band.offset) optLines.push(`    offset: ${Number(band.offset).toFixed(1)},`);
    if (band.includeSource) optLines.push("    include_source: true,");
    if (band.includeEndpoint === false) optLines.push("    include_endpoint: false,");
    if (optLines.length > 0) {
      lines.push("let opts = RegionOptions {");
      lines.push(...optLines);
      lines.push("    ..Default::default()");
      lines.push("};");
    } else {
      lines.push("let opts = RegionOptions::default();");
    }
    lines.push("if let Some(hit) = page.find(&anchor_sel)? {");
    lines.push(`    let mut region = hit.${band.direction}(&opts)?;`);
    if (band.expandTop || band.expandBottom || band.expandRight) {
      lines.push(
        `    region = region.expand(${Number(band.expandTop || 0).toFixed(1)}, ${Number(
          band.expandBottom || 0
        ).toFixed(1)}, 0.0, ${Number(band.expandRight || 0).toFixed(1)})?;`
      );
    }
    lines.push(
      `    let indices = region.select_indices(&page.elements, &inner_sel, ${rustOverlap(band.overlap)})?;`
    );
    lines.push("}");
  }
  return lines.join("\n");
}
