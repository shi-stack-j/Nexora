/**
 * Lightweight, linear-time O(n) syntax highlighter supporting 24+ common
 * programming, query, markup, config, and shell languages with a safe
 * generic fallback for unknown languages.
 */

const LANGUAGE_ALIASES = {
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  node: "javascript",
  javascript: "javascript",
  jsx: "jsx",
  ts: "typescript",
  mts: "typescript",
  typescript: "typescript",
  tsx: "tsx",
  py: "python",
  python: "python",
  python3: "python",
  rs: "rust",
  rust: "rust",
  java: "java",
  c: "c",
  h: "c",
  cpp: "cpp",
  "c++": "cpp",
  cc: "cpp",
  cxx: "cpp",
  hpp: "cpp",
  cs: "csharp",
  "c#": "csharp",
  csharp: "csharp",
  go: "go",
  golang: "go",
  php: "php",
  rb: "ruby",
  ruby: "ruby",
  kt: "kotlin",
  kts: "kotlin",
  kotlin: "kotlin",
  swift: "swift",
  sql: "sql",
  mysql: "sql",
  postgres: "sql",
  postgresql: "sql",
  sqlite: "sql",
  html: "html",
  htm: "html",
  xml: "xml",
  svg: "xml",
  css: "css",
  scss: "css",
  json: "json",
  jsonc: "json",
  yaml: "yaml",
  yml: "yaml",
  sh: "bash",
  bash: "bash",
  zsh: "bash",
  shell: "bash",
  console: "bash",
  ps1: "powershell",
  pwsh: "powershell",
  powershell: "powershell",
  md: "markdown",
  markdown: "markdown",
  text: "plaintext",
  txt: "plaintext",
  plain: "plaintext",
};

const DISPLAY_NAMES = {
  javascript: "JavaScript",
  jsx: "JSX",
  typescript: "TypeScript",
  tsx: "TSX",
  python: "Python",
  rust: "Rust",
  java: "Java",
  c: "C",
  cpp: "C++",
  csharp: "C#",
  go: "Go",
  php: "PHP",
  ruby: "Ruby",
  kotlin: "Kotlin",
  swift: "Swift",
  sql: "SQL",
  html: "HTML",
  xml: "XML",
  css: "CSS",
  json: "JSON",
  yaml: "YAML",
  bash: "Bash",
  powershell: "PowerShell",
  markdown: "Markdown",
  plaintext: "Text",
};

export function normalizeLanguage(rawLang) {
  const clean = String(rawLang || "")
    .trim()
    .toLowerCase()
    .replace(/^language-/, "");
  if (!clean) return { id: "plaintext", label: "Code" };
  const id = LANGUAGE_ALIASES[clean] || clean;
  const label = DISPLAY_NAMES[id] || clean.toUpperCase();
  return { id, label };
}

const JS_KEYWORDS = new Set([
  "abstract", "as", "async", "await", "break", "case", "catch", "class", "const",
  "continue", "debugger", "default", "delete", "do", "else", "enum", "export",
  "extends", "false", "finally", "for", "from", "function", "get", "if",
  "implements", "import", "in", "instanceof", "interface", "let", "new", "null",
  "of", "package", "private", "protected", "public", "readonly", "return", "set",
  "static", "super", "switch", "this", "throw", "true", "try", "type", "typeof",
  "undefined", "var", "void", "while", "with", "yield",
]);

const PYTHON_KEYWORDS = new Set([
  "and", "as", "assert", "async", "await", "break", "class", "continue", "def",
  "del", "elif", "else", "except", "False", "finally", "for", "from", "global",
  "if", "import", "in", "is", "lambda", "match", "case", "None", "nonlocal",
  "not", "or", "pass", "raise", "return", "True", "try", "while", "with", "yield",
]);

const RUST_KEYWORDS = new Set([
  "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
  "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop",
  "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static",
  "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
]);

const JAVA_KEYWORDS = new Set([
  "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char",
  "class", "const", "continue", "default", "do", "double", "else", "enum",
  "extends", "false", "final", "finally", "float", "for", "if", "implements",
  "import", "instanceof", "int", "interface", "long", "native", "new", "null",
  "package", "private", "protected", "public", "record", "return", "sealed",
  "short", "static", "super", "switch", "synchronized", "this", "throw", "throws",
  "transient", "true", "try", "var", "void", "volatile", "while",
]);

const C_FAMILY_KEYWORDS = new Set([
  "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr",
  "continue", "default", "delete", "do", "double", "else", "enum", "explicit",
  "extern", "false", "final", "float", "for", "friend", "goto", "if", "inline",
  "int", "long", "namespace", "new", "noexcept", "null", "nullptr", "operator",
  "override", "private", "protected", "public", "return", "short", "signed",
  "sizeof", "static", "struct", "switch", "template", "this", "throw", "true",
  "try", "typedef", "typename", "union", "unsigned", "using", "virtual", "void",
  "volatile", "while", "async", "await", "var", "string", "decimal", "internal",
  "readonly", "sealed", "interface", "record", "foreach", "in", "is", "as",
]);

const GO_KEYWORDS = new Set([
  "break", "case", "chan", "const", "continue", "default", "defer", "else",
  "fallthrough", "false", "for", "func", "go", "goto", "if", "import", "interface",
  "map", "nil", "package", "range", "return", "select", "struct", "switch", "true",
  "type", "var",
]);

const PHP_KEYWORDS = new Set([
  "abstract", "and", "array", "as", "break", "case", "catch", "class", "clone",
  "const", "continue", "declare", "default", "do", "echo", "else", "elseif",
  "empty", "enum", "extends", "false", "final", "finally", "fn", "for", "foreach",
  "function", "global", "if", "implements", "include", "instanceof", "interface",
  "isset", "match", "namespace", "new", "null", "or", "private", "protected",
  "public", "readonly", "require", "return", "static", "switch", "throw", "trait",
  "true", "try", "unset", "use", "var", "while", "yield",
]);

const RUBY_KEYWORDS = new Set([
  "alias", "and", "begin", "break", "case", "class", "def", "defined?", "do",
  "else", "elsif", "end", "ensure", "false", "for", "if", "in", "module", "next",
  "nil", "not", "or", "redo", "rescue", "retry", "return", "self", "super", "then",
  "true", "undef", "unless", "until", "when", "while", "yield", "require",
]);

const KOTLIN_KEYWORDS = new Set([
  "abstract", "as", "break", "by", "class", "companion", "const", "constructor",
  "continue", "data", "do", "else", "enum", "false", "final", "finally", "for",
  "fun", "if", "import", "in", "init", "interface", "internal", "is", "lateinit",
  "null", "object", "open", "out", "override", "package", "private", "protected",
  "public", "return", "sealed", "super", "suspend", "this", "throw", "true", "try",
  "typealias", "val", "var", "when", "while",
]);

const SWIFT_KEYWORDS = new Set([
  "actor", "as", "async", "await", "break", "case", "catch", "class", "continue",
  "default", "defer", "do", "else", "enum", "extension", "false", "for", "func",
  "guard", "if", "import", "in", "init", "inout", "is", "let", "nil", "private",
  "protocol", "public", "repeat", "return", "self", "Self", "static", "struct",
  "super", "switch", "throw", "throws", "true", "try", "typealias", "var", "where",
  "while",
]);

const SQL_KEYWORDS = new Set([
  "select", "from", "where", "insert", "into", "values", "update", "set", "delete",
  "create", "table", "drop", "alter", "index", "primary", "key", "foreign", "join",
  "inner", "left", "right", "full", "outer", "on", "as", "and", "or", "not", "null",
  "is", "in", "like", "between", "group", "by", "having", "order", "asc", "desc",
  "limit", "offset", "distinct", "union", "all", "case", "when", "then", "else",
  "end", "exists", "count", "sum", "avg", "min", "max", "with", "true", "false",
]);

const BASH_KEYWORDS = new Set([
  "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until",
  "case", "esac", "function", "return", "export", "local", "echo", "exit", "cd",
  "ls", "pwd", "mkdir", "rm", "cp", "mv", "cat", "grep", "find", "curl", "npm",
  "node", "git", "cargo", "python", "pip", "docker", "sudo", "true", "false",
]);

const PS_KEYWORDS = new Set([
  "function", "param", "begin", "process", "end", "if", "elseif", "else", "switch",
  "for", "foreach", "while", "do", "until", "return", "break", "continue", "try",
  "catch", "finally", "throw", "in", "true", "false", "null", "import-module",
  "get-childitem", "set-location", "write-output", "write-host", "select-string",
  "get-content", "set-content", "new-item", "remove-item", "test-path",
]);

function getLanguageSpec(id) {
  switch (id) {
    case "javascript":
    case "jsx":
    case "typescript":
    case "tsx":
      return { keywords: JS_KEYWORDS, slashComment: true, blockComment: true, hashComment: false, caseInsensitive: false };
    case "python":
      return { keywords: PYTHON_KEYWORDS, slashComment: false, blockComment: false, hashComment: true, caseInsensitive: false };
    case "rust":
      return { keywords: RUST_KEYWORDS, slashComment: true, blockComment: true, hashComment: false, caseInsensitive: false };
    case "java":
      return { keywords: JAVA_KEYWORDS, slashComment: true, blockComment: true, hashComment: false, caseInsensitive: false };
    case "c":
    case "cpp":
    case "csharp":
      return { keywords: C_FAMILY_KEYWORDS, slashComment: true, blockComment: true, hashComment: false, caseInsensitive: false };
    case "go":
      return { keywords: GO_KEYWORDS, slashComment: true, blockComment: true, hashComment: false, caseInsensitive: false };
    case "php":
      return { keywords: PHP_KEYWORDS, slashComment: true, blockComment: true, hashComment: true, caseInsensitive: false };
    case "ruby":
      return { keywords: RUBY_KEYWORDS, slashComment: false, blockComment: false, hashComment: true, caseInsensitive: false };
    case "kotlin":
    case "swift":
      return { keywords: id === "kotlin" ? KOTLIN_KEYWORDS : SWIFT_KEYWORDS, slashComment: true, blockComment: true, hashComment: false, caseInsensitive: false };
    case "sql":
      return { keywords: SQL_KEYWORDS, slashComment: false, blockComment: true, dashComment: true, hashComment: false, caseInsensitive: true };
    case "bash":
      return { keywords: BASH_KEYWORDS, slashComment: false, blockComment: false, hashComment: true, caseInsensitive: false };
    case "powershell":
      return { keywords: PS_KEYWORDS, slashComment: false, blockComment: false, hashComment: true, caseInsensitive: true };
    default:
      return null;
  }
}

function tokenizeJson(code) {
  const tokens = [];
  let i = 0;
  while (i < code.length) {
    const ch = code[i];
    if (ch === '"') {
      let j = i + 1;
      while (j < code.length) {
        if (code[j] === "\\") j += 2;
        else if (code[j] === '"') {
          j += 1;
          break;
        } else j += 1;
      }
      const raw = code.slice(i, j);
      let k = j;
      while (k < code.length && (code[k] === " " || code[k] === "\t")) k += 1;
      tokens.push({ type: code[k] === ":" ? "property" : "string", value: raw });
      i = j;
      continue;
    }
    if (/[-\d]/.test(ch) && (ch !== "-" || /\d/.test(code[i + 1] || ""))) {
      let j = i + 1;
      while (j < code.length && /[\d.eE+-]/.test(code[j])) j += 1;
      tokens.push({ type: "number", value: code.slice(i, j) });
      i = j;
      continue;
    }
    if (/[a-z]/.test(ch)) {
      let j = i;
      while (j < code.length && /[a-z]/.test(code[j])) j += 1;
      const word = code.slice(i, j);
      tokens.push({
        type: word === "true" || word === "false" || word === "null" ? "keyword" : "plain",
        value: word,
      });
      i = j;
      continue;
    }
    if (/[{}\[\]:,]/.test(ch)) {
      tokens.push({ type: "punctuation", value: ch });
      i += 1;
      continue;
    }
    tokens.push({ type: "plain", value: ch });
    i += 1;
  }
  return mergeAdjacentTokens(tokens);
}

function tokenizeMarkup(code) {
  const tokens = [];
  let i = 0;
  while (i < code.length) {
    if (code.startsWith("<!--", i)) {
      const end = code.indexOf("-->", i + 4);
      const stop = end === -1 ? code.length : end + 3;
      tokens.push({ type: "comment", value: code.slice(i, stop) });
      i = stop;
      continue;
    }
    if (code[i] === "<" && (code[i + 1] === "/" || /[A-Za-z!?]/.test(code[i + 1] || ""))) {
      const end = code.indexOf(">", i + 1);
      const stop = end === -1 ? code.length : end + 1;
      const rawTag = code.slice(i, stop);
      // Lightly split tag name / attrs / strings
      let j = 0;
      while (j < rawTag.length) {
        const c = rawTag[j];
        if (c === '"' || c === "'") {
          let k = j + 1;
          while (k < rawTag.length && rawTag[k] !== c) k += 1;
          if (k < rawTag.length) k += 1;
          tokens.push({ type: "string", value: rawTag.slice(j, k) });
          j = k;
        } else if (c === "<" || c === ">" || c === "/" || c === "=") {
          tokens.push({ type: "punctuation", value: c });
          j += 1;
        } else if (/[A-Za-z0-9_:-]/.test(c)) {
          let k = j;
          while (k < rawTag.length && /[A-Za-z0-9_:-]/.test(rawTag[k])) k += 1;
          const prev = rawTag[j - 1];
          tokens.push({
            type: prev === "<" || prev === "/" ? "tag" : "attr",
            value: rawTag.slice(j, k),
          });
          j = k;
        } else {
          tokens.push({ type: "plain", value: c });
          j += 1;
        }
      }
      i = stop;
      continue;
    }
    tokens.push({ type: "plain", value: code[i] });
    i += 1;
  }
  return mergeAdjacentTokens(tokens);
}

function tokenizeYaml(code) {
  const tokens = [];
  const lines = code.split("\n");
  for (let li = 0; li < lines.length; li++) {
    const line = lines[li];
    if (line.trim().startsWith("#")) {
      tokens.push({ type: "comment", value: line });
    } else {
      const m = line.match(/^(\s*(?:-\s+)?)([A-Za-z0-9_.-]+)(\s*:\s*)(.*)$/);
      if (m) {
        if (m[1]) tokens.push({ type: "plain", value: m[1] });
        tokens.push({ type: "property", value: m[2] });
        tokens.push({ type: "punctuation", value: m[3] });
        const val = m[4];
        if (/^(true|false|null|~)$/i.test(val.trim())) {
          tokens.push({ type: "keyword", value: val });
        } else if (/^-?\d+(\.\d+)?$/.test(val.trim())) {
          tokens.push({ type: "number", value: val });
        } else if (/^["'].*["']$/.test(val.trim())) {
          tokens.push({ type: "string", value: val });
        } else {
          tokens.push({ type: "plain", value: val });
        }
      } else {
        tokens.push({ type: "plain", value: line });
      }
    }
    if (li < lines.length - 1) tokens.push({ type: "plain", value: "\n" });
  }
  return mergeAdjacentTokens(tokens);
}

function tokenizeCss(code) {
  const tokens = [];
  let i = 0;
  while (i < code.length) {
    if (code.startsWith("/*", i)) {
      const end = code.indexOf("*/", i + 2);
      const stop = end === -1 ? code.length : end + 2;
      tokens.push({ type: "comment", value: code.slice(i, stop) });
      i = stop;
      continue;
    }
    if (code[i] === '"' || code[i] === "'") {
      const q = code[i];
      let j = i + 1;
      while (j < code.length) {
        if (code[j] === "\\") j += 2;
        else if (code[j] === q) {
          j += 1;
          break;
        } else j += 1;
      }
      tokens.push({ type: "string", value: code.slice(i, j) });
      i = j;
      continue;
    }
    if (code[i] === "#" && /[0-9a-fA-F]{3,8}\b/.test(code.slice(i + 1))) {
      let j = i + 1;
      while (j < code.length && /[0-9a-fA-F]/.test(code[j])) j += 1;
      tokens.push({ type: "number", value: code.slice(i, j) });
      i = j;
      continue;
    }
    if (/[A-Za-z_@-]/.test(code[i])) {
      let j = i;
      while (j < code.length && /[A-Za-z0-9_@-]/.test(code[j])) j += 1;
      const word = code.slice(i, j);
      let k = j;
      while (k < code.length && code[k] === " ") k += 1;
      tokens.push({
        type: word.startsWith("@") ? "keyword" : code[k] === ":" ? "property" : "plain",
        value: word,
      });
      i = j;
      continue;
    }
    if (/\d/.test(code[i])) {
      let j = i;
      while (j < code.length && /[\d.a-z%]/.test(code[j])) j += 1;
      tokens.push({ type: "number", value: code.slice(i, j) });
      i = j;
      continue;
    }
    if (/[{};:(),]/.test(code[i])) {
      tokens.push({ type: "punctuation", value: code[i] });
      i += 1;
      continue;
    }
    tokens.push({ type: "plain", value: code[i] });
    i += 1;
  }
  return mergeAdjacentTokens(tokens);
}

function mergeAdjacentTokens(tokens) {
  if (tokens.length <= 1) return tokens;
  const out = [tokens[0]];
  for (let i = 1; i < tokens.length; i++) {
    const prev = out[out.length - 1];
    const cur = tokens[i];
    if (prev.type === cur.type) {
      prev.value += cur.value;
    } else {
      out.push(cur);
    }
  }
  return out;
}

export function tokenizeCode(code, rawLang) {
  if (!code) return [];
  const { id } = normalizeLanguage(rawLang);
  if (id === "plaintext" || id === "markdown") {
    return [{ type: "plain", value: code }];
  }
  if (id === "json") return tokenizeJson(code);
  if (id === "html" || id === "xml") return tokenizeMarkup(code);
  if (id === "yaml") return tokenizeYaml(code);
  if (id === "css") return tokenizeCss(code);

  const spec = getLanguageSpec(id) || {
    keywords: new Set(),
    slashComment: true,
    blockComment: true,
    hashComment: false,
    caseInsensitive: false,
  };

  const tokens = [];
  let i = 0;

  while (i < code.length) {
    const ch = code[i];

    // Comments
    if (spec.slashComment && code.startsWith("//", i)) {
      const end = code.indexOf("\n", i);
      const stop = end === -1 ? code.length : end;
      tokens.push({ type: "comment", value: code.slice(i, stop) });
      i = stop;
      continue;
    }
    if (spec.blockComment && code.startsWith("/*", i)) {
      const end = code.indexOf("*/", i + 2);
      const stop = end === -1 ? code.length : end + 2;
      tokens.push({ type: "comment", value: code.slice(i, stop) });
      i = stop;
      continue;
    }
    if (spec.dashComment && code.startsWith("--", i)) {
      const end = code.indexOf("\n", i);
      const stop = end === -1 ? code.length : end;
      tokens.push({ type: "comment", value: code.slice(i, stop) });
      i = stop;
      continue;
    }
    if (spec.hashComment && ch === "#") {
      const end = code.indexOf("\n", i);
      const stop = end === -1 ? code.length : end;
      tokens.push({ type: "comment", value: code.slice(i, stop) });
      i = stop;
      continue;
    }

    // Strings ("...", '...', `...`)
    if (ch === '"' || ch === "'" || ch === "`") {
      const quote = ch;
      let j = i + 1;
      while (j < code.length) {
        if (code[j] === "\\") j += 2;
        else if (code[j] === quote) {
          j += 1;
          break;
        } else j += 1;
      }
      tokens.push({ type: "string", value: code.slice(i, j) });
      i = j;
      continue;
    }

    // Numbers
    if (/\d/.test(ch)) {
      let j = i + 1;
      while (j < code.length && /[0-9a-fA-FxXoObB._]/.test(code[j])) j += 1;
      tokens.push({ type: "number", value: code.slice(i, j) });
      i = j;
      continue;
    }

    // Identifiers / keywords / types / function calls
    if (/[A-Za-z_$]/.test(ch)) {
      let j = i + 1;
      while (j < code.length && /[A-Za-z0-9_$-]/.test(code[j])) {
        // Only allow '-' in identifier for PowerShell cmdlets like Write-Host
        if (code[j] === "-" && id !== "powershell") break;
        j += 1;
      }
      const word = code.slice(i, j);
      const lookup = spec.caseInsensitive ? word.toLowerCase() : word;
      if (spec.keywords.has(lookup)) {
        tokens.push({ type: "keyword", value: word });
      } else if (code[j] === "(") {
        tokens.push({ type: "function", value: word });
      } else if (/^[A-Z][A-Za-z0-9_]*$/.test(word) && word.length > 1) {
        tokens.push({ type: "type", value: word });
      } else {
        tokens.push({ type: "plain", value: word });
      }
      i = j;
      continue;
    }

    if (/[=+\-*/<>!&|%?:]/.test(ch)) {
      tokens.push({ type: "operator", value: ch });
      i += 1;
      continue;
    }

    if (/[(){}\[\],.;]/.test(ch)) {
      tokens.push({ type: "punctuation", value: ch });
      i += 1;
      continue;
    }

    tokens.push({ type: "plain", value: ch });
    i += 1;
  }

  return mergeAdjacentTokens(tokens);
}
