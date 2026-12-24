/**
 * Pure, dependency-free LaTeX math subset parser -> AST.
 * Converts inline and block equations (fractions, roots, powers, subscripts,
 * Greek letters, operators, relations, matrices, text styling) into structured
 * nodes rendered natively as React elements with zero external fonts or HTML injection.
 */

const SYMBOLS = {
  // Lowercase Greek
  alpha: "α", beta: "β", gamma: "γ", delta: "δ", epsilon: "ε", varepsilon: "ε",
  zeta: "ζ", eta: "η", theta: "θ", vartheta: "ϑ", iota: "ι", kappa: "κ",
  lambda: "λ", mu: "μ", nu: "ν", xi: "ξ", pi: "π", rho: "ρ", sigma: "σ",
  tau: "τ", upsilon: "υ", phi: "φ", varphi: "φ", chi: "χ", psi: "ψ", omega: "ω",
  // Uppercase Greek
  Gamma: "Γ", Delta: "Δ", Theta: "Θ", Lambda: "Λ", Xi: "Ξ", Pi: "Π",
  Sigma: "Σ", Upsilon: "Υ", Phi: "Φ", Psi: "Ψ", Omega: "Ω",
  // Operators & calculus
  sum: "∑", prod: "∏", int: "∫", iint: "∬", oint: "∮", partial: "∂",
  nabla: "∇", infty: "∞", pm: "±", mp: "∓", times: "×", cdot: "·",
  div: "÷", ast: "∗", star: "⋆", circ: "∘", bullet: "•",
  // Relations
  leq: "≤", le: "≤", geq: "≥", ge: "≥", neq: "≠", ne: "≠", approx: "≈",
  equiv: "≡", sim: "∼", simeq: "≃", propto: "∝", perp: "⊥", parallel: "∥",
  // Sets & logic
  in: "∈", notin: "∉", subset: "⊂", subseteq: "⊆", supset: "⊃",
  supseteq: "⊇", cup: "∪", cap: "∩", emptyset: "∅", forall: "∀",
  exists: "∃", neg: "¬", land: "∧", lor: "∨",
  // Arrows
  to: "→", rightarrow: "→", leftarrow: "←", leftrightarrow: "↔",
  Rightarrow: "⇒", Leftarrow: "⇐", iff: "⟺", Rightarrow: "⇒",
  mapsto: "↦", uparrow: "↑", downarrow: "↓",
  // Misc
  cdots: "⋯", ldots: "…", dots: "…", vdots: "⋮", therefore: "∴", because: "∵",
  degree: "°", angle: "∠", prime: "′", ell: "ℓ", hbar: "ℏ",
  quad: " ", qquad: "  ", ",": " ", ";": " ", ":": " ", "!": "",
  "{": "{", "}": "}", "%": "%", "$": "$", "&": "&", "_": "_",
};

const BLACKBOARD = {
  R: "ℝ", N: "ℕ", Z: "ℤ", Q: "ℚ", C: "ℂ", P: "ℙ", E: "𝔼", F: "𝔽",
};

const FUNCTION_NAMES = new Set([
  "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan",
  "sinh", "cosh", "tanh", "log", "ln", "exp", "lim", "min", "max", "sup",
  "inf", "det", "dim", "ker", "gcd", "lcm", "mod", "deg", "arg", "Pr",
]);

function skipWhitespace(src, i) {
  while (i < src.length && /\s/.test(src[i])) i += 1;
  return i;
}

function readBracedGroup(src, i) {
  i = skipWhitespace(src, i);
  if (src[i] === "{") {
    let depth = 1;
    let j = i + 1;
    while (j < src.length && depth > 0) {
      if (src[j] === "\\") j += 2;
      else if (src[j] === "{") {
        depth += 1;
        j += 1;
      } else if (src[j] === "}") {
        depth -= 1;
        if (depth > 0) j += 1;
      } else {
        j += 1;
      }
    }
    return { content: src.slice(i + 1, j), next: Math.min(j + 1, src.length) };
  }
  if (src[i] === "\\") {
    const cmd = readCommand(src, i);
    return { content: src.slice(i, cmd.next), next: cmd.next };
  }
  if (i < src.length) {
    return { content: src[i], next: i + 1 };
  }
  return { content: "", next: i };
}

function readOptionalBracket(src, i) {
  i = skipWhitespace(src, i);
  if (src[i] !== "[") return null;
  const close = src.indexOf("]", i + 1);
  if (close === -1) return null;
  return { content: src.slice(i + 1, close), next: close + 1 };
}

function readCommand(src, i) {
  let j = i + 1;
  if (j < src.length && /[A-Za-z]/.test(src[j])) {
    while (j < src.length && /[A-Za-z]/.test(src[j])) j += 1;
    return { name: src.slice(i + 1, j), next: j };
  }
  if (j < src.length) {
    return { name: src[j], next: j + 1 };
  }
  return { name: "", next: j };
}

function parseAtom(src, i) {
  i = skipWhitespace(src, i);
  if (i >= src.length) return { node: null, next: i };
  const ch = src[i];

  if (ch === "{") {
    const grp = readBracedGroup(src, i);
    return { node: { type: "seq", children: parseMath(grp.content) }, next: grp.next };
  }

  if (ch === "\\") {
    const { name, next } = readCommand(src, i);
    if (name === "left" || name === "right") {
      const n2 = skipWhitespace(src, next);
      if (src[n2] === ".") return { node: { type: "text", value: "" }, next: n2 + 1 };
      if (src[n2] === "\\") {
        const sub = readCommand(src, n2);
        return {
          node: { type: "text", value: SYMBOLS[sub.name] ?? sub.name },
          next: sub.next,
        };
      }
      return { node: { type: "text", value: src[n2] || "" }, next: Math.min(n2 + 1, src.length) };
    }
    if (name === "frac" || name === "dfrac" || name === "tfrac") {
      const num = readBracedGroup(src, next);
      const den = readBracedGroup(src, num.next);
      return {
        node: { type: "frac", num: parseMath(num.content), den: parseMath(den.content) },
        next: den.next,
      };
    }
    if (name === "sqrt") {
      const opt = readOptionalBracket(src, next);
      const body = readBracedGroup(src, opt ? opt.next : next);
      return {
        node: {
          type: "sqrt",
          index: opt ? parseMath(opt.content) : null,
          body: parseMath(body.content),
        },
        next: body.next,
      };
    }
    if (name === "text" || name === "textrm" || name === "mathrm") {
      const grp = readBracedGroup(src, next);
      return { node: { type: "roman", value: grp.content }, next: grp.next };
    }
    if (name === "mathbf" || name === "textbf" || name === "boldsymbol") {
      const grp = readBracedGroup(src, next);
      return { node: { type: "bold", children: parseMath(grp.content) }, next: grp.next };
    }
    if (name === "mathbb") {
      const grp = readBracedGroup(src, next);
      const mapped = grp.content
        .split("")
        .map((c) => BLACKBOARD[c] || c)
        .join("");
      return { node: { type: "roman", value: mapped }, next: grp.next };
    }
    if (name === "overline" || name === "bar") {
      const grp = readBracedGroup(src, next);
      return { node: { type: "overline", children: parseMath(grp.content) }, next: grp.next };
    }
    if (name === "hat") {
      const grp = readBracedGroup(src, next);
      return { node: { type: "seq", children: [...parseMath(grp.content), { type: "text", value: "\u0302" }] }, next: grp.next };
    }
    if (name === "vec") {
      const grp = readBracedGroup(src, next);
      return { node: { type: "seq", children: [...parseMath(grp.content), { type: "text", value: "\u20D7" }] }, next: grp.next };
    }
    if (name === "begin") {
      const env = readBracedGroup(src, next);
      const endTag = `\\end{${env.content}}`;
      const endPos = src.indexOf(endTag, env.next);
      if (endPos !== -1) {
        const inner = src.slice(env.next, endPos);
        const rows = inner
          .split(/\\\\/)
          .map((r) => r.trim())
          .filter(Boolean)
          .map((r) => r.split("&").map((cell) => parseMath(cell.trim())));
        return {
          node: { type: "matrix", env: env.content.trim(), rows },
          next: endPos + endTag.length,
        };
      }
    }
    if (name === "\\") {
      return { node: { type: "break" }, next };
    }
    if (FUNCTION_NAMES.has(name)) {
      return { node: { type: "fn", value: name }, next };
    }
    if (Object.prototype.hasOwnProperty.call(SYMBOLS, name)) {
      return { node: { type: "op", value: SYMBOLS[name] }, next };
    }
    return { node: { type: "text", value: name }, next };
  }

  // Operators get clean visual spacing
  if (ch === "+" || ch === "=" || ch === "<" || ch === ">") {
    return { node: { type: "op", value: ` ${ch} ` }, next: i + 1 };
  }
  if (ch === "-") {
    return { node: { type: "op", value: "−" }, next: i + 1 };
  }
  if (/[A-Za-z]/.test(ch)) {
    return { node: { type: "var", value: ch }, next: i + 1 };
  }
  return { node: { type: "text", value: ch }, next: i + 1 };
}

export function parseMath(source) {
  const src = String(source || "").trim();
  if (!src) return [];
  const nodes = [];
  let i = 0;

  while (i < src.length) {
    i = skipWhitespace(src, i);
    if (i >= src.length) break;

    if (src[i] === "^" || src[i] === "_") {
      const isSup = src[i] === "^";
      const grp = readBracedGroup(src, i + 1);
      const parsedScript = parseMath(grp.content);
      const prev = nodes.pop() || { type: "text", value: "" };
      if (prev.type === "subsup") {
        if (isSup) prev.sup = parsedScript;
        else prev.sub = parsedScript;
        nodes.push(prev);
      } else {
        nodes.push({
          type: "subsup",
          base: prev,
          sup: isSup ? parsedScript : null,
          sub: isSup ? null : parsedScript,
        });
      }
      i = grp.next;
      continue;
    }

    const { node, next } = parseAtom(src, i);
    if (node) nodes.push(node);
    i = next > i ? next : i + 1;
  }

  return nodes;
}
