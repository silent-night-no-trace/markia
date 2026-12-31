/**
 * Lightweight, zero-dependency, lazy-loaded LaTeX-to-MathML Core compiler for Markia.
 *
 * Uses W3C MathML Core (`<math xmlns="http://www.w3.org/1998/Math/MathML">`), natively
 * hardware-accelerated in macOS WKWebView (Safari 16.4+), Windows WebView2 (Chromium),
 * and Linux WebKitGTK — avoiding ~3 MB of KaTeX JS + WOFF2 fonts while loading strictly
 * on-demand via dynamic `import("./math-renderer.ts")`.
 */

const MATHML_NS = "http://www.w3.org/1998/Math/MathML";

function escapeMathXml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

const SYMBOLS: Record<string, { tag: "mi" | "mo"; text: string; largeOp?: boolean }> = {
  // Lowercase Greek
  alpha: { tag: "mi", text: "α" },
  beta: { tag: "mi", text: "β" },
  gamma: { tag: "mi", text: "γ" },
  delta: { tag: "mi", text: "δ" },
  epsilon: { tag: "mi", text: "ϵ" },
  varepsilon: { tag: "mi", text: "ε" },
  zeta: { tag: "mi", text: "ζ" },
  eta: { tag: "mi", text: "η" },
  theta: { tag: "mi", text: "θ" },
  vartheta: { tag: "mi", text: "ϑ" },
  iota: { tag: "mi", text: "ι" },
  kappa: { tag: "mi", text: "κ" },
  lambda: { tag: "mi", text: "λ" },
  mu: { tag: "mi", text: "μ" },
  nu: { tag: "mi", text: "ν" },
  xi: { tag: "mi", text: "ξ" },
  pi: { tag: "mi", text: "π" },
  rho: { tag: "mi", text: "ρ" },
  sigma: { tag: "mi", text: "σ" },
  tau: { tag: "mi", text: "τ" },
  upsilon: { tag: "mi", text: "υ" },
  phi: { tag: "mi", text: "ϕ" },
  varphi: { tag: "mi", text: "φ" },
  chi: { tag: "mi", text: "χ" },
  psi: { tag: "mi", text: "ψ" },
  omega: { tag: "mi", text: "ω" },
  // Uppercase Greek
  Gamma: { tag: "mi", text: "Γ" },
  Delta: { tag: "mi", text: "Δ" },
  Theta: { tag: "mi", text: "Θ" },
  Lambda: { tag: "mi", text: "Λ" },
  Xi: { tag: "mi", text: "Ξ" },
  Pi: { tag: "mi", text: "Π" },
  Sigma: { tag: "mi", text: "Σ" },
  Phi: { tag: "mi", text: "Φ" },
  Psi: { tag: "mi", text: "Ψ" },
  Omega: { tag: "mi", text: "Ω" },
  // Special constants & calculus
  infty: { tag: "mi", text: "∞" },
  partial: { tag: "mo", text: "∂" },
  nabla: { tag: "mo", text: "∇" },
  ell: { tag: "mi", text: "ℓ" },
  hbar: { tag: "mi", text: "ℏ" },
  emptyset: { tag: "mi", text: "∅" },
  varnothing: { tag: "mi", text: "∅" },
  forall: { tag: "mo", text: "∀" },
  exists: { tag: "mo", text: "∃" },
  neg: { tag: "mo", text: "¬" },
  // Big operators
  sum: { tag: "mo", text: "∑", largeOp: true },
  prod: { tag: "mo", text: "∏", largeOp: true },
  coprod: { tag: "mo", text: "∐", largeOp: true },
  int: { tag: "mo", text: "∫", largeOp: true },
  iint: { tag: "mo", text: "∬", largeOp: true },
  iiint: { tag: "mo", text: "∭", largeOp: true },
  oint: { tag: "mo", text: "∮", largeOp: true },
  bigcup: { tag: "mo", text: "⋃", largeOp: true },
  bigcap: { tag: "mo", text: "⋂", largeOp: true },
  bigoplus: { tag: "mo", text: "⨁", largeOp: true },
  bigotimes: { tag: "mo", text: "⨂", largeOp: true },
  lim: { tag: "mo", text: "lim", largeOp: true },
  sup: { tag: "mo", text: "sup", largeOp: true },
  inf: { tag: "mo", text: "inf", largeOp: true },
  max: { tag: "mo", text: "max", largeOp: true },
  min: { tag: "mo", text: "min", largeOp: true },
  argmax: { tag: "mo", text: "arg max", largeOp: true },
  argmin: { tag: "mo", text: "arg min", largeOp: true },
  // Named math functions
  sin: { tag: "mi", text: "sin" },
  cos: { tag: "mi", text: "cos" },
  tan: { tag: "mi", text: "tan" },
  cot: { tag: "mi", text: "cot" },
  sec: { tag: "mi", text: "sec" },
  csc: { tag: "mi", text: "csc" },
  log: { tag: "mi", text: "log" },
  ln: { tag: "mi", text: "ln" },
  exp: { tag: "mi", text: "exp" },
  det: { tag: "mi", text: "det" },
  dim: { tag: "mi", text: "dim" },
  deg: { tag: "mi", text: "deg" },
  gcd: { tag: "mi", text: "gcd" },
  // Binary operators & relations
  pm: { tag: "mo", text: "±" },
  mp: { tag: "mo", text: "∓" },
  times: { tag: "mo", text: "×" },
  div: { tag: "mo", text: "÷" },
  cdot: { tag: "mo", text: "⋅" },
  cdots: { tag: "mo", text: "⋯" },
  ldots: { tag: "mo", text: "…" },
  dots: { tag: "mo", text: "…" },
  vdots: { tag: "mo", text: "⋮" },
  ddots: { tag: "mo", text: "⋱" },
  ast: { tag: "mo", text: "∗" },
  star: { tag: "mo", text: "⋆" },
  oplus: { tag: "mo", text: "⊕" },
  otimes: { tag: "mo", text: "⊗" },
  leq: { tag: "mo", text: "≤" },
  le: { tag: "mo", text: "≤" },
  geq: { tag: "mo", text: "≥" },
  ge: { tag: "mo", text: "≥" },
  neq: { tag: "mo", text: "≠" },
  ne: { tag: "mo", text: "≠" },
  approx: { tag: "mo", text: "≈" },
  equiv: { tag: "mo", text: "≡" },
  sim: { tag: "mo", text: "∼" },
  simeq: { tag: "mo", text: "≃" },
  cong: { tag: "mo", text: "≅" },
  propto: { tag: "mo", text: "∝" },
  ll: { tag: "mo", text: "≪" },
  gg: { tag: "mo", text: "≫" },
  in: { tag: "mo", text: "∈" },
  notin: { tag: "mo", text: "∉" },
  ni: { tag: "mo", text: "∋" },
  subset: { tag: "mo", text: "⊂" },
  subseteq: { tag: "mo", text: "⊆" },
  supset: { tag: "mo", text: "⊃" },
  supseteq: { tag: "mo", text: "⊇" },
  cup: { tag: "mo", text: "∪" },
  cap: { tag: "mo", text: "∩" },
  setminus: { tag: "mo", text: "∖" },
  land: { tag: "mo", text: "∧" },
  lor: { tag: "mo", text: "∨" },
  perp: { tag: "mo", text: "⊥" },
  parallel: { tag: "mo", text: "∥" },
  mid: { tag: "mo", text: "∣" },
  // Arrows
  to: { tag: "mo", text: "→" },
  rightarrow: { tag: "mo", text: "→" },
  leftarrow: { tag: "mo", text: "←" },
  leftrightarrow: { tag: "mo", text: "↔" },
  Rightarrow: { tag: "mo", text: "⇒" },
  Leftarrow: { tag: "mo", text: "⇐" },
  Leftrightarrow: { tag: "mo", text: "⇔" },
  iff: { tag: "mo", text: "⟺" },
  implies: { tag: "mo", text: "⟹" },
  mapsto: { tag: "mo", text: "↦" },
  longmapsto: { tag: "mo", text: "⟼" },
  longrightarrow: { tag: "mo", text: "⟶" },
  uparrow: { tag: "mo", text: "↑" },
  downarrow: { tag: "mo", text: "↓" },
  // Brackets
  langle: { tag: "mo", text: "⟨" },
  rangle: { tag: "mo", text: "⟩" },
  lceil: { tag: "mo", text: "⌈" },
  rceil: { tag: "mo", text: "⌉" },
  lfloor: { tag: "mo", text: "⌊" },
  rfloor: { tag: "mo", text: "⌋" },
};

const ACCENTS: Record<string, string> = {
  hat: "^",
  widehat: "^",
  bar: "¯",
  overline: "¯",
  vec: "→",
  overrightarrow: "→",
  tilde: "~",
  widetilde: "~",
  dot: "˙",
  ddot: "¨",
};

const BLACKBOARD_BOLD: Record<string, string> = {
  C: "ℂ",
  H: "ℍ",
  N: "ℕ",
  P: "ℙ",
  Q: "ℚ",
  R: "ℝ",
  Z: "ℤ",
};

interface ParsedAtom {
  xml: string;
  underOverCapable?: boolean;
}

class LatexParser {
  private src: string;
  private pos = 0;
  private displayMode: boolean;

  constructor(src: string, displayMode: boolean) {
    this.src = src;
    this.displayMode = displayMode;
  }

  private peek(): string {
    return this.src[this.pos] ?? "";
  }

  private skipSpaces() {
    while (this.pos < this.src.length && /\s/.test(this.src[this.pos])) {
      this.pos++;
    }
  }

  private readCommandName(): string {
    const start = this.pos;
    if (start >= this.src.length) return "";
    if (!/[A-Za-z]/.test(this.src[start])) {
      this.pos++;
      return this.src[start];
    }
    while (this.pos < this.src.length && /[A-Za-z]/.test(this.src[this.pos])) {
      this.pos++;
    }
    return this.src.slice(start, this.pos);
  }

  private readRawBraceGroup(): string {
    this.skipSpaces();
    if (this.peek() !== "{") {
      const ch = this.peek();
      if (!ch) return "";
      this.pos++;
      return ch;
    }
    this.pos++; // skip '{'
    let depth = 1;
    const start = this.pos;
    while (this.pos < this.src.length && depth > 0) {
      const ch = this.src[this.pos];
      if (ch === "\\" && this.pos + 1 < this.src.length) {
        this.pos += 2;
        continue;
      }
      if (ch === "{") depth++;
      else if (ch === "}") depth--;
      this.pos++;
    }
    return this.src.slice(start, Math.max(start, this.pos - 1));
  }

  private readBracketOptional(): string | null {
    this.skipSpaces();
    if (this.peek() !== "[") return null;
    this.pos++;
    const start = this.pos;
    let depth = 1;
    while (this.pos < this.src.length && depth > 0) {
      const ch = this.src[this.pos];
      if (ch === "[") depth++;
      else if (ch === "]") depth--;
      this.pos++;
    }
    return this.src.slice(start, Math.max(start, this.pos - 1));
  }

  private readDelimiterToken(): string {
    this.skipSpaces();
    const ch = this.peek();
    if (!ch) return "";
    if (ch === "\\") {
      this.pos++;
      const cmd = this.readCommandName();
      if (cmd === "{" || cmd === "lbrace") return "{";
      if (cmd === "}" || cmd === "rbrace") return "}";
      if (cmd === "|") return "‖";
      return SYMBOLS[cmd]?.text ?? cmd;
    }
    this.pos++;
    return ch === "." ? "" : ch;
  }

  parseExpression(stopOnRight = false): string {
    const items: string[] = [];
    while (this.pos < this.src.length) {
      this.skipSpaces();
      if (this.pos >= this.src.length) break;
      if (this.peek() === "}") break;

      if (stopOnRight && this.src.startsWith("\\right", this.pos)) {
        const nextCh = this.src[this.pos + 6] ?? "";
        if (!/[A-Za-z]/.test(nextCh)) {
          break;
        }
      }

      const atom = this.parseScriptedAtom();
      if (atom) items.push(atom);
    }
    if (items.length === 0) return "<mrow></mrow>";
    if (items.length === 1) return items[0];
    return `<mrow>${items.join("")}</mrow>`;
  }

  private parseScriptedAtom(): string {
    const base = this.parsePrimaryAtom();
    if (!base) return "";

    let sub: string | null = null;
    let sup: string | null = null;

    while (this.pos < this.src.length) {
      this.skipSpaces();
      const ch = this.peek();
      if (ch === "_" && sub === null) {
        this.pos++;
        sub = this.parseSingleArgXml();
      } else if (ch === "^" && sup === null) {
        this.pos++;
        sup = this.parseSingleArgXml();
      } else if (ch === "'") {
        let primes = "";
        while (this.peek() === "'") {
          primes += "′";
          this.pos++;
        }
        sup = sup ? `<mrow>${sup}<mo>${primes}</mo></mrow>` : `<mo>${primes}</mo>`;
      } else {
        break;
      }
    }

    const useUnderOver = this.displayMode && Boolean(base.underOverCapable);
    if (sub !== null && sup !== null) {
      return useUnderOver
        ? `<munderover>${base.xml}${sub}${sup}</munderover>`
        : `<msubsup>${base.xml}${sub}${sup}</msubsup>`;
    }
    if (sub !== null) {
      return useUnderOver
        ? `<munder>${base.xml}${sub}</munder>`
        : `<msub>${base.xml}${sub}</msub>`;
    }
    if (sup !== null) {
      return useUnderOver
        ? `<mover>${base.xml}${sup}</mover>`
        : `<msup>${base.xml}${sup}</msup>`;
    }
    return base.xml;
  }

  private parseSingleArgXml(): string {
    this.skipSpaces();
    if (this.peek() === "{") {
      const inner = this.readRawBraceGroup();
      return compileInnerFragment(inner, this.displayMode);
    }
    const atom = this.parsePrimaryAtom();
    return atom?.xml ?? "<mrow></mrow>";
  }

  private parsePrimaryAtom(): ParsedAtom | null {
    this.skipSpaces();
    if (this.pos >= this.src.length) return null;

    const ch = this.peek();
    if (ch === "{") {
      const inner = this.readRawBraceGroup();
      return { xml: compileInnerFragment(inner, this.displayMode) };
    }
    if (ch === "}") {
      this.pos++;
      return null;
    }

    if (ch === "\\") {
      this.pos++;
      const cmd = this.readCommandName();
      return this.handleCommand(cmd);
    }

    // Number literal
    if (/[0-9]/.test(ch)) {
      const start = this.pos;
      while (this.pos < this.src.length && /[0-9.]/.test(this.src[this.pos])) {
        this.pos++;
      }
      return { xml: `<mn>${escapeMathXml(this.src.slice(start, this.pos))}</mn>` };
    }

    // Single Latin identifier
    if (/[A-Za-z]/.test(ch)) {
      this.pos++;
      return { xml: `<mi>${ch}</mi>` };
    }

    // Operators & punctuation
    this.pos++;
    const mapped = ch === "-" ? "−" : ch === "*" ? "∗" : ch;
    return { xml: `<mo>${escapeMathXml(mapped)}</mo>` };
  }

  private handleCommand(cmd: string): ParsedAtom {
    if (!cmd) return { xml: "" };

    // Escaped literals
    if (cmd === "{" || cmd === "}" || cmd === "%" || cmd === "$" || cmd === "_" || cmd === "#" || cmd === "&") {
      return { xml: `<mo>${escapeMathXml(cmd)}</mo>` };
    }
    if (cmd === "," || cmd === ";" || cmd === ":" || cmd === "quad" || cmd === "qquad") {
      const w = cmd === "qquad" ? "2em" : cmd === "quad" ? "1em" : "0.22em";
      return { xml: `<mspace width="${w}" />` };
    }
    if (cmd === "!") {
      return { xml: "" };
    }
    if (cmd === "\\") {
      return { xml: `<mspace linebreak="newline" />` };
    }

    if (cmd === "frac" || cmd === "dfrac" || cmd === "tfrac") {
      const num = this.parseSingleArgXml();
      const den = this.parseSingleArgXml();
      return { xml: `<mfrac>${num}${den}</mfrac>` };
    }

    if (cmd === "binom") {
      const top = this.parseSingleArgXml();
      const bot = this.parseSingleArgXml();
      return {
        xml: `<mrow><mo>(</mo><mfrac linethickness="0">${top}${bot}</mfrac><mo>)</mo></mrow>`,
      };
    }

    if (cmd === "sqrt") {
      const deg = this.readBracketOptional();
      const rad = this.parseSingleArgXml();
      if (deg) {
        const degXml = compileInnerFragment(deg, false);
        return { xml: `<mroot>${rad}${degXml}</mroot>` };
      }
      return { xml: `<msqrt>${rad}</msqrt>` };
    }

    if (cmd === "left") {
      const openDelim = this.readDelimiterToken();
      const body = this.parseExpression(true);
      let closeDelim = "";
      this.skipSpaces();
      if (this.src.startsWith("\\right", this.pos)) {
        this.pos += 6;
        closeDelim = this.readDelimiterToken();
      }
      return {
        xml: `<mrow>${openDelim ? `<mo stretchy="true">${escapeMathXml(openDelim)}</mo>` : ""}${body}${closeDelim ? `<mo stretchy="true">${escapeMathXml(closeDelim)}</mo>` : ""}</mrow>`,
      };
    }

    if (cmd === "text" || cmd === "textrm" || cmd === "textbf" || cmd === "textit") {
      const txt = this.readRawBraceGroup();
      const weight = cmd === "textbf" ? ` style="font-weight:700"` : "";
      return { xml: `<mtext${weight}>${escapeMathXml(txt)}</mtext>` };
    }

    if (cmd === "operatorname") {
      const op = this.readRawBraceGroup();
      return { xml: `<mo>${escapeMathXml(op)}</mo>`, underOverCapable: true };
    }

    if (cmd === "mathbb") {
      const raw = this.readRawBraceGroup().trim();
      const out = [...raw].map((c) => BLACKBOARD_BOLD[c] ?? c).join("");
      return { xml: `<mi mathvariant="double-struck">${escapeMathXml(out)}</mi>` };
    }

    if (
      cmd === "mathbf" ||
      cmd === "bm" ||
      cmd === "mathrm" ||
      cmd === "mathit" ||
      cmd === "mathcal" ||
      cmd === "mathtt"
    ) {
      const variant =
        cmd === "mathbf" || cmd === "bm"
          ? "bold"
          : cmd === "mathrm"
            ? "normal"
            : cmd === "mathcal"
              ? "script"
              : cmd === "mathtt"
                ? "monospace"
                : "italic";
      const raw = this.readRawBraceGroup().trim();
      return { xml: `<mi mathvariant="${variant}">${escapeMathXml(raw)}</mi>` };
    }

    if (cmd === "underline") {
      const inner = this.parseSingleArgXml();
      return { xml: `<munder>${inner}<mo stretchy="true">_</mo></munder>` };
    }

    if (cmd in ACCENTS) {
      const inner = this.parseSingleArgXml();
      const acc = ACCENTS[cmd];
      const stretchy = cmd.startsWith("wide") || cmd === "overline" || cmd === "overrightarrow" ? ` stretchy="true"` : "";
      return { xml: `<mover accent="true">${inner}<mo${stretchy}>${escapeMathXml(acc)}</mo></mover>` };
    }

    if (cmd === "begin") {
      const env = this.readRawBraceGroup().trim();
      const endMarker = `\\end{${env}}`;
      const endIdx = this.src.indexOf(endMarker, this.pos);
      const bodyRaw =
        endIdx >= 0 ? this.src.slice(this.pos, endIdx) : this.src.slice(this.pos);
      this.pos = endIdx >= 0 ? endIdx + endMarker.length : this.src.length;
      return { xml: renderEnvironment(env, bodyRaw, this.displayMode) };
    }

    const sym = SYMBOLS[cmd];
    if (sym) {
      const variant = sym.tag === "mi" && sym.text.length > 1 ? ` mathvariant="normal"` : "";
      return {
        xml: `<${sym.tag}${variant}>${escapeMathXml(sym.text)}</${sym.tag}>`,
        underOverCapable: sym.largeOp,
      };
    }

    return { xml: `<mi>${escapeMathXml(cmd)}</mi>` };
  }
}

function splitLatexRows(body: string): string[][] {
  const rows: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < body.length; i++) {
    const ch = body[i];
    if (ch === "{") depth++;
    else if (ch === "}" && depth > 0) depth--;
    else if (ch === "\\" && body[i + 1] === "\\" && depth === 0) {
      rows.push(body.slice(start, i));
      i++;
      start = i + 1;
    }
  }
  const tail = body.slice(start).trim();
  if (tail || rows.length === 0) rows.push(tail);

  return rows
    .filter((r) => r.trim().length > 0)
    .map((row) => {
      const cols: string[] = [];
      let d = 0;
      let cStart = 0;
      for (let i = 0; i < row.length; i++) {
        const ch = row[i];
        if (ch === "\\" && row[i + 1] === "&") {
          i++;
          continue;
        }
        if (ch === "{") d++;
        else if (ch === "}" && d > 0) d--;
        else if (ch === "&" && d === 0) {
          cols.push(row.slice(cStart, i));
          cStart = i + 1;
        }
      }
      cols.push(row.slice(cStart));
      return cols;
    });
}

function renderEnvironment(env: string, bodyRaw: string, displayMode: boolean): string {
  const grid = splitLatexRows(bodyRaw);
  const tableRows = grid
    .map(
      (cols) =>
        `<mtr>${cols
          .map((cell) => `<mtd>${compileInnerFragment(cell.trim(), displayMode)}</mtd>`)
          .join("")}</mtr>`
    )
    .join("");
  const table = `<mtable>${tableRows}</mtable>`;

  if (env === "pmatrix") return `<mrow><mo stretchy="true">(</mo>${table}<mo stretchy="true">)</mo></mrow>`;
  if (env === "bmatrix") return `<mrow><mo stretchy="true">[</mo>${table}<mo stretchy="true">]</mo></mrow>`;
  if (env === "Bmatrix") return `<mrow><mo stretchy="true">{</mo>${table}<mo stretchy="true">}</mo></mrow>`;
  if (env === "vmatrix") return `<mrow><mo stretchy="true">|</mo>${table}<mo stretchy="true">|</mo></mrow>`;
  if (env === "Vmatrix") return `<mrow><mo stretchy="true">‖</mo>${table}<mo stretchy="true">‖</mo></mrow>`;
  if (env === "cases") return `<mrow><mo stretchy="true">{</mo>${table}</mrow>`;
  return table;
}

function compileInnerFragment(latex: string, displayMode: boolean): string {
  const parser = new LatexParser(latex, displayMode);
  return parser.parseExpression(false);
}

const MATH_CACHE = new Map<string, string>();
const MAX_MATH_CACHE = 256;

export function compileLatexToMathML(latex: string, displayMode = false): string {
  const key = `${displayMode ? "D:" : "I:"}${latex.trim()}`;
  const cached = MATH_CACHE.get(key);
  if (cached) return cached;

  const inner = compileInnerFragment(latex.trim(), displayMode);
  const displayAttr = displayMode ? ` display="block"` : ` display="inline"`;
  const out = `<math xmlns="${MATHML_NS}"${displayAttr}>${inner}</math>`;

  if (MATH_CACHE.size >= MAX_MATH_CACHE) {
    const oldest = MATH_CACHE.keys().next().value;
    if (oldest !== undefined) MATH_CACHE.delete(oldest);
  }
  MATH_CACHE.set(key, out);
  return out;
}
