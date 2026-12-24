import { memo, useCallback, useMemo, useState } from "react";
import { Check, Copy } from "lucide-react";
import { parseMarkdown } from "../utils/markdownParser";
import { normalizeLanguage, tokenizeCode } from "../utils/syntaxHighlighter";
import { parseMath } from "../utils/mathRenderer";

const STREAMING_HIGHLIGHT_CHAR_LIMIT = 8000;

function renderMathNodes(nodes, keyPrefix = "m") {
  return nodes.map((node, idx) => {
    const key = `${keyPrefix}-${idx}`;
    switch (node.type) {
      case "var":
        return (
          <i key={key} className="md-math__var">
            {node.value}
          </i>
        );
      case "op":
        return (
          <span key={key} className="md-math__op">
            {node.value}
          </span>
        );
      case "fn":
        return (
          <span key={key} className="md-math__fn">
            {node.value}
          </span>
        );
      case "roman":
        return (
          <span key={key} className="md-math__roman">
            {node.value}
          </span>
        );
      case "bold":
        return (
          <strong key={key} className="md-math__bold">
            {renderMathNodes(node.children, key)}
          </strong>
        );
      case "overline":
        return (
          <span key={key} className="md-math__overline">
            {renderMathNodes(node.children, key)}
          </span>
        );
      case "seq":
        return <span key={key}>{renderMathNodes(node.children, key)}</span>;
      case "frac":
        return (
          <span key={key} className="md-math__frac">
            <span className="md-math__num">{renderMathNodes(node.num, `${key}n`)}</span>
            <span className="md-math__den">{renderMathNodes(node.den, `${key}d`)}</span>
          </span>
        );
      case "sqrt":
        return (
          <span key={key} className="md-math__sqrt">
            {node.index && (
              <sup className="md-math__sqrt-idx">{renderMathNodes(node.index, `${key}i`)}</sup>
            )}
            <span className="md-math__radical" aria-hidden="true">
              √
            </span>
            <span className="md-math__radicand">{renderMathNodes(node.body, `${key}b`)}</span>
          </span>
        );
      case "subsup":
        return (
          <span key={key} className="md-math__subsup">
            {renderMathNodes([node.base], `${key}b`)}
            {node.sub && <sub className="md-math__sub">{renderMathNodes(node.sub, `${key}l`)}</sub>}
            {node.sup && <sup className="md-math__sup">{renderMathNodes(node.sup, `${key}u`)}</sup>}
          </span>
        );
      case "matrix": {
        const delim =
          node.env === "bmatrix"
            ? ["[", "]"]
            : node.env === "vmatrix"
              ? ["|", "|"]
              : node.env === "pmatrix"
                ? ["(", ")"]
                : ["", ""];
        return (
          <span key={key} className="md-math__matrix-wrap">
            {delim[0] && <span className="md-math__delim">{delim[0]}</span>}
            <span className="md-math__matrix">
              {node.rows.map((row, ri) => (
                <span key={`${key}-r${ri}`} className="md-math__matrix-row">
                  {row.map((cell, ci) => (
                    <span key={`${key}-r${ri}c${ci}`} className="md-math__matrix-cell">
                      {renderMathNodes(cell, `${key}-r${ri}c${ci}`)}
                    </span>
                  ))}
                </span>
              ))}
            </span>
            {delim[1] && <span className="md-math__delim">{delim[1]}</span>}
          </span>
        );
      }
      case "break":
        return <br key={key} />;
      default:
        return <span key={key}>{node.value || ""}</span>;
    }
  });
}

export const MathNode = memo(function MathNode({ raw, display = false, incomplete = false }) {
  const ast = useMemo(() => parseMath(raw), [raw]);
  if (display) {
    return (
      <div
        className={`md-math-block ${incomplete ? "md-math-block--streaming" : ""}`}
        role="math"
        aria-label={raw}
      >
        <span className="md-math md-math--display">{renderMathNodes(ast, "mb")}</span>
      </div>
    );
  }
  return (
    <span className="md-math md-math--inline" role="math" aria-label={raw}>
      {renderMathNodes(ast, "mi")}
    </span>
  );
});

export const CodeBlock = memo(function CodeBlock({ code, language, incomplete = false }) {
  const [copied, setCopied] = useState(false);
  const meta = useMemo(() => normalizeLanguage(language), [language]);

  // Avoid expensive tokenization on huge in-flight streaming code blocks;
  // complete highlighting runs automatically as soon as the fence closes or completes.
  const tokens = useMemo(() => {
    if (incomplete && code.length > STREAMING_HIGHLIGHT_CHAR_LIMIT) {
      return [{ type: "plain", value: code }];
    }
    return tokenizeCode(code, meta.id);
  }, [code, incomplete, meta.id]);

  const handleCopy = useCallback(async () => {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {
      // Clipboard may be unavailable outside secure desktop context
    }
  }, [code]);

  return (
    <div className="md-code-block" data-language={meta.id}>
      <div className="md-code-block__header">
        <span className="md-code-block__lang">{meta.label}</span>
        <button
          type="button"
          className="md-code-block__copy"
          onClick={handleCopy}
          aria-label={`Copy ${meta.label} code`}
          title="Copy code"
        >
          {copied ? (
            <>
              <Check size={12} strokeWidth={2.2} aria-hidden="true" />
              <span>Copied</span>
            </>
          ) : (
            <>
              <Copy size={12} strokeWidth={1.9} aria-hidden="true" />
              <span>Copy code</span>
            </>
          )}
        </button>
      </div>
      <div className="md-code-block__scroll">
        <pre className="md-code-block__pre">
          <code className={`md-code-block__code language-${meta.id}`}>
            {tokens.map((tok, idx) =>
              tok.type === "plain" ? (
                tok.value
              ) : (
                <span key={idx} className={`tok-${tok.type}`}>
                  {tok.value}
                </span>
              ),
            )}
          </code>
        </pre>
      </div>
    </div>
  );
});

function renderInlineNodes(nodes, keyPrefix = "in") {
  return nodes.map((node, idx) => {
    const key = `${keyPrefix}-${idx}`;
    switch (node.type) {
      case "text":
        return node.value;
      case "break":
        return <br key={key} />;
      case "strong":
        return <strong key={key}>{renderInlineNodes(node.children, key)}</strong>;
      case "em":
        return <em key={key}>{renderInlineNodes(node.children, key)}</em>;
      case "strike":
        return <del key={key}>{renderInlineNodes(node.children, key)}</del>;
      case "code":
        return (
          <code key={key} className="md-inline-code">
            {node.value}
          </code>
        );
      case "math_inline":
        return <MathNode key={key} raw={node.raw} incomplete={node.incomplete} />;
      case "link":
        return (
          <a
            key={key}
            href={node.href}
            target="_blank"
            rel="noopener noreferrer"
            className="md-link"
          >
            {renderInlineNodes(node.children, key)}
          </a>
        );
      default:
        return null;
    }
  });
}

function renderList(list, key) {
  const Tag = list.ordered ? "ol" : "ul";
  const hasTasks = !list.ordered && list.items.some((item) => item.checked !== null);
  return (
    <Tag
      key={key}
      start={list.ordered && list.start !== 1 ? list.start : undefined}
      className={`md-list ${list.ordered ? "md-list--ordered" : "md-list--unordered"} ${
        hasTasks ? "md-list--tasks" : ""
      }`}
    >
      {list.items.map((item, idx) => {
        const itemKey = `${key}-i${idx}`;
        const isTask = item.checked !== null;
        return (
          <li key={itemKey} className={isTask ? "md-task-item" : undefined}>
            {isTask && (
              <input
                type="checkbox"
                checked={Boolean(item.checked)}
                readOnly
                tabIndex={-1}
                aria-label={item.checked ? "Completed task" : "Incomplete task"}
                className="md-task-checkbox"
              />
            )}
            <span className={isTask && item.checked ? "md-task-done" : undefined}>
              {renderInlineNodes(item.children, itemKey)}
            </span>
            {item.sublists.map((sub, si) => renderList(sub, `${itemKey}-s${si}`))}
          </li>
        );
      })}
    </Tag>
  );
}

function renderBlocks(blocks, keyPrefix = "b") {
  return blocks.map((block, idx) => {
    const key = `${keyPrefix}-${idx}`;
    switch (block.type) {
      case "heading": {
        const Tag = `h${Math.min(6, Math.max(1, block.level))}`;
        return (
          <Tag key={key} className={`md-heading md-h${block.level}`}>
            {renderInlineNodes(block.children, key)}
          </Tag>
        );
      }
      case "paragraph":
        return (
          <p key={key} className="md-p">
            {renderInlineNodes(block.children, key)}
          </p>
        );
      case "code":
        return (
          <CodeBlock
            key={key}
            code={block.code}
            language={block.language}
            incomplete={block.incomplete}
          />
        );
      case "math_block":
        return (
          <MathNode key={key} raw={block.raw} display incomplete={block.incomplete} />
        );
      case "blockquote":
        return (
          <blockquote key={key} className="md-blockquote">
            {renderBlocks(block.blocks, key)}
          </blockquote>
        );
      case "list":
        return renderList(block, key);
      case "hr":
        return <hr key={key} className="md-hr" />;
      case "table":
        return (
          <div key={key} className="md-table-wrap">
            <table className="md-table">
              <thead>
                <tr>
                  {block.headers.map((cell, ci) => (
                    <th
                      key={`${key}-h${ci}`}
                      style={block.alignments[ci] ? { textAlign: block.alignments[ci] } : undefined}
                    >
                      {renderInlineNodes(cell, `${key}-h${ci}`)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {block.rows.map((row, ri) => (
                  <tr key={`${key}-r${ri}`}>
                    {row.map((cell, ci) => (
                      <td
                        key={`${key}-r${ri}c${ci}`}
                        style={
                          block.alignments[ci] ? { textAlign: block.alignments[ci] } : undefined
                        }
                      >
                        {renderInlineNodes(cell, `${key}-r${ri}c${ci}`)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        );
      default:
        return null;
    }
  });
}

export const MarkdownRenderer = memo(function MarkdownRenderer({
  content,
  streaming = false,
  compact = false,
  className = "",
}) {
  const blocks = useMemo(
    () => parseMarkdown(content || "", { isStreaming: streaming }),
    [content, streaming],
  );

  if (blocks.length === 0) {
    return null;
  }

  return (
    <div
      className={`md-root ${compact ? "md-root--compact" : ""} ${
        streaming ? "md-root--streaming" : ""
      } ${className}`.trim()}
    >
      {renderBlocks(blocks)}
    </div>
  );
});
