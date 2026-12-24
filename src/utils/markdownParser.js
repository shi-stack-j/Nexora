/**
 * Universal, dependency-free Markdown + GFM + Math AST parser.
 * Produces pure AST nodes rendered as React elements (never raw HTML strings),
 * so script injection and unsafe HTML execution are structurally impossible.
 */

const SAFE_URL_PROTOCOLS = new Set(["http:", "https:"]);

export function sanitizeUrl(rawUrl) {
  if (typeof rawUrl !== "string") return null;
  const trimmed = rawUrl.trim();
  if (!trimmed) return null;
  // Reject control characters / ASCII whitespace obfuscation like "java\tscript:"
  if (/[\u0000-\u001F\u007F]/.test(trimmed)) return null;
  try {
    const parsed = new URL(trimmed);
    if (!SAFE_URL_PROTOCOLS.has(parsed.protocol.toLowerCase())) {
      return null;
    }
    return parsed.href;
  } catch {
    return null;
  }
}

function isHorizontalRule(line) {
  const t = line.trim();
  return /^(?:(\*\s*){3,}|(-\s*){3,}|(_\s*){3,})$/.test(t);
}

function parseHeading(line) {
  const match = line.match(/^(#{1,6})\s+(.+?)(?:\s+#+\s*)?$/);
  if (!match) return null;
  return { level: match[1].length, text: match[2].trim() };
}

function parseFenceOpen(line) {
  const match = line.match(/^(\s{0,3})(`{3,}|~{3,})([^\r\n]*)$/);
  if (!match) return null;
  const marker = match[2];
  const info = match[3].trim();
  // Per CommonMark, backtick fence info strings cannot contain backticks.
  if (marker[0] === "`" && info.includes("`")) return null;
  const language = info.split(/\s+/)[0] || "";
  return { char: marker[0], length: marker.length, language };
}

function isFenceClose(line, fence) {
  const trimmed = line.trim();
  if (!trimmed.length) return false;
  const re = new RegExp(`^${fence.char === "~" ? "~" : "`"}{${fence.length},}\\s*$`);
  return re.test(trimmed);
}

function splitTableRow(line) {
  let trimmed = line.trim();
  if (trimmed.startsWith("|")) trimmed = trimmed.slice(1);
  if (trimmed.endsWith("|") && !trimmed.endsWith("\\|")) {
    trimmed = trimmed.slice(0, -1);
  }
  const cells = [];
  let current = "";
  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i];
    if (ch === "\\" && trimmed[i + 1] === "|") {
      current += "|";
      i += 1;
    } else if (ch === "|") {
      cells.push(current.trim());
      current = "";
    } else {
      current += ch;
    }
  }
  cells.push(current.trim());
  return cells;
}

function parseTableSeparator(line) {
  const trimmed = line.trim();
  if (!trimmed.includes("|") && !trimmed.includes("-")) return null;
  const cells = splitTableRow(trimmed);
  if (cells.length === 0) return null;
  const alignments = [];
  for (const cell of cells) {
    if (!/^:?-{1,}:?$/.test(cell)) return null;
    if (cell.startsWith(":") && cell.endsWith(":")) alignments.push("center");
    else if (cell.endsWith(":")) alignments.push("right");
    else if (cell.startsWith(":")) alignments.push("left");
    else alignments.push(null);
  }
  return alignments;
}

function parseListMarker(line) {
  const match = line.match(/^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/);
  if (!match) return null;
  const indent = match[1].replace(/\t/g, "  ").length;
  const marker = match[2];
  const ordered = /^\d/.test(marker);
  const start = ordered ? parseInt(marker, 10) : 1;
  let body = match[3];
  let checked = null;
  if (!ordered) {
    const taskMatch = body.match(/^\[([ xX])\]\s+(.*)$/);
    if (taskMatch) {
      checked = taskMatch[1].toLowerCase() === "x";
      body = taskMatch[2];
    }
  }
  return { indent, ordered, start, checked, body };
}

function isBlockBoundary(line, nextLine) {
  if (!line.trim()) return true;
  if (parseFenceOpen(line)) return true;
  if (parseHeading(line)) return true;
  if (isHorizontalRule(line)) return true;
  if (/^\s{0,3}>/.test(line)) return true;
  if (parseListMarker(line)) return true;
  if (line.trim().startsWith("$$") || line.trim().startsWith("\\[")) return true;
  if (nextLine !== undefined && line.includes("|") && parseTableSeparator(nextLine)) {
    return true;
  }
  return false;
}

function isLikelyMathSpan(raw) {
  const trimmed = raw.trim();
  if (!trimmed) return false;
  // Reject empty or currency-like spans: "$100 to $200" -> "100 to "
  if (/^\d[\d.,]*\s+/.test(raw) || /\s+\d[\d.,]*$/.test(raw)) return false;
  if (/^\s|\s$/.test(raw)) return false;
  return true;
}

function findMatchingBackticks(text, startIdx, tickLen) {
  let i = startIdx;
  while (i < text.length) {
    if (text[i] === "`") {
      let run = 0;
      while (text[i + run] === "`") run += 1;
      if (run === tickLen) return i;
      i += run;
    } else {
      i += 1;
    }
  }
  return -1;
}

function findClosingDelimiter(text, startIdx, delim) {
  let i = startIdx;
  while (i <= text.length - delim.length) {
    if (text[i] === "\\") {
      i += 2;
      continue;
    }
    if (text.startsWith(delim, i)) return i;
    i += 1;
  }
  return -1;
}

function trimAutoUrl(url) {
  let end = url.length;
  while (end > 0 && /[.,;:!?'"\]]/.test(url[end - 1])) {
    end -= 1;
  }
  // Balance trailing closing parenthesis if URL has fewer '(' than ')'
  while (end > 0 && url[end - 1] === ")") {
    const slice = url.slice(0, end);
    const opens = (slice.match(/\(/g) || []).length;
    const closes = (slice.match(/\)/g) || []).length;
    if (closes > opens) end -= 1;
    else break;
  }
  return url.slice(0, end);
}

/**
 * Parses inline Markdown: code, math, links, autolinks, strong, em, strikethrough, escapes.
 */
export function parseInline(text, options = {}) {
  const isStreaming = Boolean(options.isStreaming);
  const tokens = [];
  let buffer = "";
  let i = 0;

  const flushText = () => {
    if (buffer) {
      tokens.push({ type: "text", value: buffer });
      buffer = "";
    }
  };

  while (i < text.length) {
    const ch = text[i];

    // Hard / soft newline preserved cleanly for emails, poems, and structured prose
    if (ch === "\n") {
      flushText();
      tokens.push({ type: "break" });
      i += 1;
      continue;
    }

    // Backslash escape or inline LaTeX \( ... \)
    if (ch === "\\") {
      if (text[i + 1] === "(") {
        const close = text.indexOf("\\)", i + 2);
        if (close !== -1) {
          flushText();
          tokens.push({ type: "math_inline", raw: text.slice(i + 2, close).trim() });
          i = close + 2;
          continue;
        } else if (isStreaming) {
          flushText();
          tokens.push({ type: "math_inline", raw: text.slice(i + 2).trim(), incomplete: true });
          i = text.length;
          continue;
        }
      }
      if (i + 1 < text.length && /[\\`*_{}[\]()#+\-.!|~$<>]/.test(text[i + 1])) {
        buffer += text[i + 1];
        i += 2;
        continue;
      }
    }

    // Inline code (`...` or ``...``)
    if (ch === "`") {
      let tickLen = 0;
      while (text[i + tickLen] === "`") tickLen += 1;
      const close = findMatchingBackticks(text, i + tickLen, tickLen);
      if (close !== -1) {
        flushText();
        let code = text.slice(i + tickLen, close);
        if (code.length >= 2 && code.startsWith(" ") && code.endsWith(" ") && code.trim().length > 0) {
          code = code.slice(1, -1);
        }
        tokens.push({ type: "code", value: code });
        i = close + tickLen;
        continue;
      } else if (isStreaming) {
        flushText();
        tokens.push({ type: "code", value: text.slice(i + tickLen), incomplete: true });
        i = text.length;
        continue;
      }
      buffer += text.slice(i, i + tickLen);
      i += tickLen;
      continue;
    }

    // Inline math $...$ (ignoring currency like $100 or $50 to $60)
    if (ch === "$" && text[i + 1] !== "$") {
      const prev = i > 0 ? text[i - 1] : " ";
      const next = text[i + 1] || "";
      if (next && next !== " " && next !== "\n" && !/\w/.test(prev)) {
        const close = findClosingDelimiter(text, i + 1, "$");
        if (close !== -1 && close > i + 1) {
          const candidate = text.slice(i + 1, close);
          if (!candidate.includes("\n") && isLikelyMathSpan(candidate)) {
            flushText();
            tokens.push({ type: "math_inline", raw: candidate });
            i = close + 1;
            continue;
          }
        }
      }
    }

    // Markdown link [label](url)
    if (ch === "[") {
      const labelEnd = text.indexOf("]", i + 1);
      if (labelEnd !== -1 && text[labelEnd + 1] === "(") {
        const urlStart = labelEnd + 2;
        let depth = 1;
        let j = urlStart;
        while (j < text.length && depth > 0) {
          if (text[j] === "(") depth += 1;
          else if (text[j] === ")") depth -= 1;
          if (depth > 0) j += 1;
        }
        if (depth === 0) {
          const label = text.slice(i + 1, labelEnd);
          const rawUrl = text.slice(urlStart, j).trim().split(/\s+/)[0] || "";
          const safeHref = sanitizeUrl(rawUrl);
          flushText();
          if (safeHref) {
            tokens.push({
              type: "link",
              href: safeHref,
              children: parseInline(label, options),
            });
          } else {
            // Unsafe protocol (e.g., javascript:, data:) — keep label text harmlessly
            tokens.push(...parseInline(label, options));
          }
          i = j + 1;
          continue;
        }
      }
    }

    // Bare autolink https://... or http://...
    if (
      (text.startsWith("https://", i) || text.startsWith("http://", i)) &&
      (i === 0 || !/[A-Za-z0-9]/.test(text[i - 1]))
    ) {
      const rest = text.slice(i);
      const match = rest.match(/^https?:\/\/[^\s<>"']+/);
      if (match) {
        const cleanUrl = trimAutoUrl(match[0]);
        const safeHref = sanitizeUrl(cleanUrl);
        if (safeHref) {
          flushText();
          tokens.push({
            type: "link",
            href: safeHref,
            children: [{ type: "text", value: cleanUrl }],
          });
          i += cleanUrl.length;
          continue;
        }
      }
    }

    // Bold + italic (***...*** or ___...___)
    if (text.startsWith("***", i) || text.startsWith("___", i)) {
      const delim = text.slice(i, i + 3);
      const close = findClosingDelimiter(text, i + 3, delim);
      if (close !== -1 && close > i + 3) {
        flushText();
        tokens.push({
          type: "strong",
          children: [
            { type: "em", children: parseInline(text.slice(i + 3, close), options) },
          ],
        });
        i = close + 3;
        continue;
      }
    }

    // Bold (**...** or __...__)
    if (text.startsWith("**", i) || text.startsWith("__", i)) {
      const delim = text.slice(i, i + 2);
      const close = findClosingDelimiter(text, i + 2, delim);
      if (close !== -1 && close > i + 2) {
        flushText();
        tokens.push({
          type: "strong",
          children: parseInline(text.slice(i + 2, close), options),
        });
        i = close + 2;
        continue;
      }
      if (isStreaming && text.slice(i + 2).trim().length > 0 && i + 2 < text.length) {
        // Defer partial bold marker only when it looks like a trailing open token at end of stream
        const tail = text.slice(i + 2);
        if (!tail.includes("\n")) {
          flushText();
          tokens.push({ type: "strong", children: parseInline(tail, options) });
          i = text.length;
          continue;
        }
      }
    }

    // Strikethrough (~~...~~)
    if (text.startsWith("~~", i)) {
      const close = findClosingDelimiter(text, i + 2, "~~");
      if (close !== -1 && close > i + 2) {
        flushText();
        tokens.push({
          type: "strike",
          children: parseInline(text.slice(i + 2, close), options),
        });
        i = close + 2;
        continue;
      }
    }

    // Italic (*...* or _..._)
    if (ch === "*" || ch === "_") {
      const prev = i > 0 ? text[i - 1] : " ";
      const next = text[i + 1] || "";
      const validOpen = next && next !== " " && (ch === "*" || !/[A-Za-z0-9]/.test(prev));
      if (validOpen) {
        let close = -1;
        for (let k = i + 1; k < text.length; k++) {
          if (text[k] === "\\") {
            k += 1;
            continue;
          }
          if (text[k] === ch && text[k - 1] !== " ") {
            if (ch === "_" && k + 1 < text.length && /[A-Za-z0-9]/.test(text[k + 1])) {
              continue;
            }
            close = k;
            break;
          }
        }
        if (close !== -1 && close > i + 1) {
          flushText();
          tokens.push({
            type: "em",
            children: parseInline(text.slice(i + 1, close), options),
          });
          i = close + 1;
          continue;
        }
      }
    }

    buffer += ch;
    i += 1;
  }

  flushText();
  return tokens;
}

function parseListBlock(lines, startIdx, options) {
  const first = parseListMarker(lines[startIdx]);
  const root = {
    type: "list",
    ordered: first.ordered,
    start: first.start,
    items: [],
  };
  const stack = [{ indent: first.indent, list: root }];
  let i = startIdx;

  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      // Allow a single blank line if the next non-empty line continues a list
      const nextNonEmpty = lines.slice(i + 1).find((l) => l.trim().length > 0);
      if (nextNonEmpty && parseListMarker(nextNonEmpty)) {
        i += 1;
        continue;
      }
      break;
    }

    const marker = parseListMarker(line);
    if (!marker) {
      // Indented continuation line belongs to current list item
      const leadingSpaces = (line.match(/^\s*/) || [""])[0].replace(/\t/g, "  ").length;
      const top = stack[stack.length - 1];
      if (leadingSpaces > top.indent && top.list.items.length > 0 && !parseFenceOpen(line)) {
        const currentItem = top.list.items[top.list.items.length - 1];
        currentItem.rawText += `\n${line.trim()}`;
        i += 1;
        continue;
      }
      break;
    }

    // Walk stack to find matching nesting level
    while (stack.length > 1 && marker.indent < stack[stack.length - 1].indent) {
      stack.pop();
    }

    const top = stack[stack.length - 1];
    if (marker.indent > top.indent && top.list.items.length > 0) {
      const parentItem = top.list.items[top.list.items.length - 1];
      const subList = {
        type: "list",
        ordered: marker.ordered,
        start: marker.start,
        items: [],
      };
      parentItem.sublists.push(subList);
      stack.push({ indent: marker.indent, list: subList });
    } else if (marker.ordered !== top.list.ordered && stack.length === 1) {
      // Different top-level list kind starts a new list block
      break;
    }

    stack[stack.length - 1].list.items.push({
      checked: marker.checked,
      rawText: marker.body,
      children: [],
      sublists: [],
    });
    i += 1;
  }

  // Finalize inline tokens recursively
  const finalizeList = (list) => {
    for (const item of list.items) {
      item.children = parseInline(item.rawText, options);
      delete item.rawText;
      for (const sub of item.sublists) finalizeList(sub);
    }
  };
  finalizeList(root);

  return { block: root, nextIdx: i };
}

/**
 * Parses a full Markdown document into a block AST.
 * Safely handles incomplete streaming code fences, math blocks, tables, lists, and headings.
 */
export function parseMarkdown(source, options = {}) {
  const input = typeof source === "string" ? source.replace(/\r\n/g, "\n").replace(/\r/g, "\n") : "";
  if (!input.trim()) return [];
  const isStreaming = Boolean(options.isStreaming);
  const lines = input.split("\n");
  const blocks = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    // Skip blank lines
    if (!line.trim()) {
      i += 1;
      continue;
    }

    // Fenced code block (``` or ~~~)
    const fence = parseFenceOpen(line);
    if (fence) {
      const codeLines = [];
      let closed = false;
      i += 1;
      while (i < lines.length) {
        if (isFenceClose(lines[i], fence)) {
          closed = true;
          i += 1;
          break;
        }
        codeLines.push(lines[i]);
        i += 1;
      }
      blocks.push({
        type: "code",
        language: fence.language,
        code: codeLines.join("\n"),
        incomplete: !closed && isStreaming,
      });
      continue;
    }

    // Display math block: $$ ... $$ or \[ ... \]
    const trimmed = line.trim();
    if (trimmed.startsWith("$$") || trimmed.startsWith("\\[")) {
      const isDollar = trimmed.startsWith("$$");
      const openDelim = isDollar ? "$$" : "\\[";
      const closeDelim = isDollar ? "$$" : "\\]";
      const afterOpen = trimmed.slice(openDelim.length);

      // Single-line block equation
      const sameLineClose = afterOpen.indexOf(closeDelim);
      if (sameLineClose !== -1) {
        blocks.push({
          type: "math_block",
          raw: afterOpen.slice(0, sameLineClose).trim(),
          incomplete: false,
        });
        i += 1;
        continue;
      }

      // Multi-line block equation
      const mathLines = afterOpen.trim() ? [afterOpen] : [];
      let closed = false;
      i += 1;
      while (i < lines.length) {
        const curTrim = lines[i].trim();
        const closePos = curTrim.indexOf(closeDelim);
        if (closePos !== -1) {
          const before = curTrim.slice(0, closePos).trim();
          if (before) mathLines.push(before);
          closed = true;
          i += 1;
          break;
        }
        mathLines.push(lines[i]);
        i += 1;
      }
      blocks.push({
        type: "math_block",
        raw: mathLines.join("\n").trim(),
        incomplete: !closed && isStreaming,
      });
      continue;
    }

    // Heading (# .. ######)
    const heading = parseHeading(line);
    if (heading) {
      blocks.push({
        type: "heading",
        level: heading.level,
        children: parseInline(heading.text, options),
      });
      i += 1;
      continue;
    }

    // Horizontal rule
    if (isHorizontalRule(line)) {
      blocks.push({ type: "hr" });
      i += 1;
      continue;
    }

    // Blockquote (> ...)
    if (/^\s{0,3}>/.test(line)) {
      const quoteLines = [];
      while (i < lines.length && (/^\s{0,3}>/.test(lines[i]) || (!isBlockBoundary(lines[i], lines[i + 1]) && quoteLines.length > 0))) {
        if (/^\s{0,3}>/.test(lines[i])) {
          quoteLines.push(lines[i].replace(/^\s{0,3}>\s?/, ""));
        } else {
          quoteLines.push(lines[i]);
        }
        i += 1;
      }
      blocks.push({
        type: "blockquote",
        blocks: parseMarkdown(quoteLines.join("\n"), options),
      });
      continue;
    }

    // GFM Table (header row + separator row)
    if (i + 1 < lines.length && line.includes("|")) {
      const alignments = parseTableSeparator(lines[i + 1]);
      if (alignments) {
        const headers = splitTableRow(line);
        const colCount = Math.max(headers.length, alignments.length);
        const rows = [];
        i += 2;
        while (i < lines.length && lines[i].trim() && lines[i].includes("|")) {
          const rowCells = splitTableRow(lines[i]);
          while (rowCells.length < colCount) rowCells.push("");
          rows.push(rowCells.slice(0, colCount).map((c) => parseInline(c, options)));
          i += 1;
        }
        while (headers.length < colCount) headers.push("");
        blocks.push({
          type: "table",
          headers: headers.slice(0, colCount).map((h) => parseInline(h, options)),
          alignments,
          rows,
          incomplete: isStreaming && i === lines.length,
        });
        continue;
      }
    }

    // Lists (ordered, unordered, nested, task lists)
    if (parseListMarker(line)) {
      const { block, nextIdx } = parseListBlock(lines, i, options);
      blocks.push(block);
      i = nextIdx;
      continue;
    }

    // Paragraph (collect consecutive non-boundary lines)
    const paraLines = [line];
    i += 1;
    while (i < lines.length && !isBlockBoundary(lines[i], lines[i + 1])) {
      paraLines.push(lines[i]);
      i += 1;
    }
    blocks.push({
      type: "paragraph",
      children: parseInline(paraLines.join("\n"), options),
    });
  }

  return blocks;
}
