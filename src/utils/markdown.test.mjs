import test from "node:test";
import assert from "node:assert/strict";
import { parseInline, parseMarkdown, sanitizeUrl } from "./markdownParser.js";
import { normalizeLanguage, tokenizeCode } from "./syntaxHighlighter.js";
import { parseMath } from "./mathRenderer.js";

test("parses headings H1-H6, paragraphs, hr, and blockquotes", () => {
  const md = [
    "# Heading 1",
    "## Heading 2",
    "###### Heading 6",
    "",
    "Hello **bold** and *italic* and ***both*** and ~~old~~ with `code`.",
    "",
    "---",
    "",
    "> Quoted line",
    "> > Nested quote",
  ].join("\n");

  const blocks = parseMarkdown(md);
  assert.equal(blocks[0].type, "heading");
  assert.equal(blocks[0].level, 1);
  assert.equal(blocks[1].level, 2);
  assert.equal(blocks[2].level, 6);
  assert.equal(blocks[3].type, "paragraph");
  const types = blocks[3].children.map((t) => t.type);
  assert.ok(types.includes("strong"));
  assert.ok(types.includes("em"));
  assert.ok(types.includes("strike"));
  assert.ok(types.includes("code"));
  assert.equal(blocks[4].type, "hr");
  assert.equal(blocks[5].type, "blockquote");
  assert.equal(blocks[5].blocks[1].type, "blockquote");
});

test("parses ordered, unordered, nested, and task lists", () => {
  const md = [
    "- Item A",
    "  - Nested 1",
    "  - Nested 2",
    "- [x] Done task",
    "- [ ] Open task",
    "",
    "1. First",
    "2. Second",
  ].join("\n");

  const blocks = parseMarkdown(md);
  assert.equal(blocks.length, 2);
  assert.equal(blocks[0].type, "list");
  assert.equal(blocks[0].ordered, false);
  assert.equal(blocks[0].items[0].sublists.length, 1);
  assert.equal(blocks[0].items[0].sublists[0].items.length, 2);
  assert.equal(blocks[0].items[1].checked, true);
  assert.equal(blocks[0].items[2].checked, false);
  assert.equal(blocks[1].ordered, true);
  assert.equal(blocks[1].items.length, 2);
});

test("parses GFM tables with column alignments and escaped pipes", () => {
  const md = [
    "| Feature | Status | Score |",
    "| :--- | :---: | ---: |",
    "| Speed | Fast | 95 |",
    "| Pipe \\| test | OK | 100 |",
  ].join("\n");

  const blocks = parseMarkdown(md);
  assert.equal(blocks.length, 1);
  assert.equal(blocks[0].type, "table");
  assert.deepEqual(blocks[0].alignments, ["left", "center", "right"]);
  assert.equal(blocks[0].headers.length, 3);
  assert.equal(blocks[0].rows.length, 2);
  assert.equal(blocks[0].rows[1][0][0].value, "Pipe | test");
});

test("preserves code indentation and highlights major languages plus unknown fallback", () => {
  const samples = [
    ["javascript", "const x = 42;\nfunction greet(name) {\n  return `Hi ${name}`;\n}"],
    ["jsx", "export function App() {\n  return <div>Hello</div>;\n}"],
    ["java", "public class Main {\n  public static void main(String[] args) {}\n}"],
    ["python", "def add(a, b):\n    # sum\n    return a + b"],
    ["rust", "pub fn main() {\n    let msg = \"hi\";\n}"],
    ["sql", "SELECT id, name FROM users WHERE active = true;"],
    ["json", '{\n  "ok": true,\n  "count": 3\n}'],
    ["unknownlang", "foo bar 123\n  indented line"],
  ];

  for (const [lang, code] of samples) {
    const blocks = parseMarkdown(`\`\`\`${lang}\n${code}\n\`\`\``);
    assert.equal(blocks.length, 1);
    assert.equal(blocks[0].type, "code");
    assert.equal(blocks[0].code, code);
    const tokens = tokenizeCode(blocks[0].code, blocks[0].language);
    const joined = tokens.map((t) => t.value).join("");
    assert.equal(joined, code, `Lossless tokenization failed for ${lang}`);
  }

  assert.equal(normalizeLanguage("js").label, "JavaScript");
  assert.equal(normalizeLanguage("py").label, "Python");
  assert.equal(normalizeLanguage("rs").label, "Rust");
  assert.equal(normalizeLanguage("cpp").label, "C++");
  assert.equal(normalizeLanguage("ps1").label, "PowerShell");
  assert.equal(normalizeLanguage("mycustom").label, "MYCUSTOM");
  assert.ok(tokenizeCode("const a = 1;", "js").some((t) => t.type === "keyword"));
  assert.ok(tokenizeCode("SELECT * FROM t", "sql").some((t) => t.type === "keyword"));
  assert.ok(tokenizeCode('{"k": 1}', "json").some((t) => t.type === "property"));
});

test("parses inline/block math and ignores literal currency prices", () => {
  const inline = parseInline("Energy is $E = mc^2$ and costs $100 to $200.");
  assert.ok(inline.some((t) => t.type === "math_inline" && t.raw === "E = mc^2"));
  const textJoined = inline
    .filter((t) => t.type === "text")
    .map((t) => t.value)
    .join("");
  assert.ok(textJoined.includes("$100 to $200"));

  const block = parseMarkdown("$$\n\\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}\n$$");
  assert.equal(block[0].type, "math_block");
  const ast = parseMath(block[0].raw);
  assert.equal(ast[0].type, "frac");

  const paren = parseInline("Recall \\(\\alpha + \\beta = \\gamma\\).");
  assert.ok(paren.some((t) => t.type === "math_inline"));

  const matrixAst = parseMath("\\begin{bmatrix} 1 & 2 \\\\ 3 & 4 \\end{bmatrix}");
  assert.equal(matrixAst[0].type, "matrix");
  assert.equal(matrixAst[0].rows.length, 2);
});

test("handles streaming incomplete code fences, lists, tables, math, and inline tokens without losing content", () => {
  const partialCode = "Intro text\n\n```python\ndef hello():\n    print('hi')";
  const codeBlocks = parseMarkdown(partialCode, { isStreaming: true });
  assert.equal(codeBlocks[0].type, "paragraph");
  assert.equal(codeBlocks[1].type, "code");
  assert.equal(codeBlocks[1].incomplete, true);
  assert.ok(codeBlocks[1].code.includes("print('hi')"));

  const partialMath = "Formula:\n$$\n\\sum_{i=1}^{n} i";
  const mathBlocks = parseMarkdown(partialMath, { isStreaming: true });
  assert.equal(mathBlocks[1].type, "math_block");
  assert.equal(mathBlocks[1].incomplete, true);
  assert.ok(mathBlocks[1].raw.includes("\\sum"));

  const partialTable = "| A | B |\n| --- | --- |\n| 1 | ";
  const tableBlocks = parseMarkdown(partialTable, { isStreaming: true });
  assert.equal(tableBlocks[0].type, "table");
  assert.equal(tableBlocks[0].incomplete, true);

  const partialList = "- Step 1\n- Step 2 in progress";
  const listBlocks = parseMarkdown(partialList, { isStreaming: true });
  assert.equal(listBlocks[0].type, "list");
  assert.equal(listBlocks[0].items.length, 2);

  const partialInline = parseInline("Working on **important detail", { isStreaming: true });
  assert.ok(partialInline.some((t) => t.type === "strong"));

  // Even when a stream ends unclosed (isStreaming: false), content must never be lost
  const endedUnclosed = parseMarkdown("```js\nconst x = 1", { isStreaming: false });
  assert.equal(endedUnclosed[0].type, "code");
  assert.equal(endedUnclosed[0].code, "const x = 1");
});

test("security: sanitizes URLs and treats raw HTML as inert text", () => {
  assert.equal(sanitizeUrl("https://example.com/docs"), "https://example.com/docs");
  assert.equal(sanitizeUrl("http://localhost:3000/api"), "http://localhost:3000/api");
  assert.equal(sanitizeUrl("javascript:alert(1)"), null);
  assert.equal(sanitizeUrl("JAVA\tSCRIPT:alert(1)"), null);
  assert.equal(sanitizeUrl("data:text/html,<script>alert(1)</script>"), null);
  assert.equal(sanitizeUrl("vbscript:msgbox(1)"), null);

  const inlineEvil = parseInline("[Click](javascript:alert(1)) and [Safe](https://openai.com)");
  assert.equal(inlineEvil.filter((t) => t.type === "link").length, 1);
  assert.equal(inlineEvil.find((t) => t.type === "link").href, "https://openai.com/");

  const scriptBlocks = parseMarkdown("<script>alert('xss')</script>\n<img src=x onerror=alert(1)>");
  assert.equal(scriptBlocks[0].type, "paragraph");
  assert.equal(scriptBlocks[0].children[0].type, "text");
  assert.ok(scriptBlocks[0].children[0].value.includes("<script>alert('xss')</script>"));
});
