import { EditorState } from "@codemirror/state";
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  detectMarkdownAutocompleteTrigger,
  rankNoteCompletions,
  rankTagCompletions,
} from "./autocomplete.ts";
import { formatMarkdownContent } from "./markdown-formatter.ts";
import {
  extractImagesFromLine,
  filterNonOverlappingReplaces,
  formatAttachmentMarkdown,
  serializeImageMarkup,
} from "./markdown-utils.ts";
import { compileLatexToMathML } from "./math-renderer.ts";
import { renderMermaidToSvg } from "./mermaid-renderer.ts";
import { createSaveScheduler } from "./save-scheduler.ts";
import { detectFrontmatterEndLine, parseGfmTableLines } from "./table-preview.ts";

describe("SaveScheduler async race & delete protection", () => {
  it("awaits in-flight async onSave Promises in flushAndWait()", async () => {
    const saved: Array<{ path: string; content: string }> = [];
    let diskFinished = false;

    const scheduler = createSaveScheduler({
      debounceMs: 500,
      async onSave(path, content) {
        await new Promise((r) => setTimeout(r, 30));
        saved.push({ path, content });
        diskFinished = true;
      },
    });

    scheduler.setPath("notes/arch.md");
    scheduler.markDirtyAndSchedule(() => "# Architecture v2");
    assert.equal(scheduler.isDirty(), true);

    await scheduler.flushAndWait(() => "# Architecture v2");
    assert.equal(diskFinished, true);
    assert.equal(scheduler.isDirty(), false);
    assert.deepEqual(saved, [{ path: "notes/arch.md", content: "# Architecture v2" }]);
  });

  it("discardPending() cancels queued debounce so deleted notes never resurrect", async () => {
    const saved: string[] = [];
    const scheduler = createSaveScheduler({
      debounceMs: 25,
      onSave(path) {
        saved.push(path);
      },
    });

    scheduler.setPath("notes/to-delete.md");
    scheduler.markDirtyAndSchedule(() => "unsaved edit right before delete");
    scheduler.discardPending();
    scheduler.setPath("");

    await new Promise((r) => setTimeout(r, 50));
    assert.deepEqual(saved, []);
    assert.equal(scheduler.isDirty(), false);
  });

  it("binds debounced save to the note path that owned the edit", async () => {
    const saved: Array<{ path: string; content: string }> = [];
    const scheduler = createSaveScheduler({
      debounceMs: 400,
      async onSave(path, content) {
        saved.push({ path, content });
      },
    });

    scheduler.setPath("notes/first.md");
    scheduler.markDirtyAndSchedule(() => "First doc body");

    await scheduler.flushAndWait(() => "First doc body");
    scheduler.setPath("notes/second.md");

    assert.deepEqual(saved, [{ path: "notes/first.md", content: "First doc body" }]);
  });
});

describe("Attachment Markdown formatting & Live Preview range safety", () => {
  it("formats image & non-image attachment links safely", () => {
    assert.equal(
      formatAttachmentMarkdown({ name: "diagram.png", type: "image/png" }, "assets/202612/diagram-123.png"),
      "![diagram](assets/202612/diagram-123.png)"
    );
    assert.equal(
      formatAttachmentMarkdown({ name: "spec (draft).pdf", type: "application/pdf" }, "assets/202612/spec (draft).pdf"),
      "[spec (draft).pdf](<assets/202612/spec (draft).pdf>)"
    );
  });

  it("drops overlapping replace decorations while keeping mark decorations", () => {
    const filtered = filterNonOverlappingReplaces([
      { from: 0, to: 16, isReplace: false, payload: "strong-mark" },
      { from: 0, to: 2, isReplace: true, payload: "strong-open-replace" },
      { from: 1, to: 3, isReplace: true, payload: "overlapping-replace-dropped" },
      { from: 2, to: 14, isReplace: false, payload: "wikilink-mark" },
      { from: 2, to: 4, isReplace: true, payload: "wikilink-open-replace" },
    ]);

    assert.deepEqual(
      filtered.map((x) => x.payload),
      [
        "strong-open-replace",
        "strong-mark",
        "wikilink-open-replace",
        "wikilink-mark",
      ]
    );
  });

  it("extracts absolute paths, Typora paths with spaces/parens, wiki image embeds, and HTML <img> tags", () => {
    const abs = extractImagesFromLine(
      "![image-20200908180933539](/usr/local/develop/markdown-source-image/image-20200908180933539.png)"
    );
    assert.equal(abs.length, 1);
    assert.equal(abs[0].alt, "image-20200908180933539");
    assert.equal(
      abs[0].src,
      "/usr/local/develop/markdown-source-image/image-20200908180933539.png"
    );

    const typoraParens = extractImagesFromLine(
      '![640](/Users/leon/Library/Application Support/typora-user-images/pic (1).png "caption")'
    );
    assert.equal(typoraParens.length, 1);
    assert.equal(
      typoraParens[0].src,
      "/Users/leon/Library/Application Support/typora-user-images/pic (1).png"
    );
    assert.equal(typoraParens[0].maxWidthPx, 640);

    const wikiAndHtml = extractImagesFromLine(
      '前文 ![[assets/arch.webp|480]] 后文 <img src="/usr/local/develop/a.png" width="320" alt="demo" />'
    );
    assert.equal(wikiAndHtml.length, 2);
    assert.equal(wikiAndHtml[0].src, "assets/arch.webp");
    assert.equal(wikiAndHtml[0].maxWidthPx, 480);
    assert.equal(wikiAndHtml[1].src, "/usr/local/develop/a.png");
    assert.equal(wikiAndHtml[1].maxWidthPx, 320);
  });

  it("parses and roundtrips Typora <img style='zoom:50%;'> and 100% Markdown restore", () => {
    const typoraZoomLine =
      '<img src="/usr/local/develop/markdown-source-image/image-20221103224641593.png" alt="image-20221103224641593" style="zoom:50%;">';
    const parsed = extractImagesFromLine(typoraZoomLine);
    assert.equal(parsed.length, 1);
    assert.equal(parsed[0].syntaxKind, "html");
    assert.equal(parsed[0].zoomPercent, 50);
    assert.equal(parsed[0].alt, "image-20221103224641593");
    assert.equal(
      parsed[0].src,
      "/usr/local/develop/markdown-source-image/image-20221103224641593.png"
    );

    // Scaling a standard Markdown image to 50% emits exact Typora HTML
    const zoomedHtml = serializeImageMarkup({
      alt: "image-20221103224838771",
      src: "/usr/local/develop/markdown-source-image/image-20221103224838771.png",
      zoomPercent: 50,
    });
    assert.equal(
      zoomedHtml,
      '<img src="/usr/local/develop/markdown-source-image/image-20221103224838771.png" alt="image-20221103224838771" style="zoom:50%;">'
    );

    // Updating `src` on a zoomed image (e.g. Copy/Move/Rename) preserves its 50% zoom
    const movedZoomed = serializeImageMarkup({
      alt: parsed[0].alt,
      src: "SpringSecurity.assets/image-20221103224641593.png",
      existingZoomPercent: parsed[0].zoomPercent,
      existingSyntaxKind: parsed[0].syntaxKind,
    });
    assert.equal(
      movedZoomed,
      '<img src="SpringSecurity.assets/image-20221103224641593.png" alt="image-20221103224641593" style="zoom:50%;">'
    );

    // Resetting to 100% restores clean standard Markdown
    const restoredMd = serializeImageMarkup({
      alt: parsed[0].alt,
      src: "SpringSecurity.assets/image-20221103224641593.png",
      zoomPercent: 100,
      existingZoomPercent: parsed[0].zoomPercent,
    });
    assert.equal(
      restoredMd,
      "![image-20221103224641593](SpringSecurity.assets/image-20221103224641593.png)"
    );
  });
});

describe("Markdown format repair & HTML-to-Markdown normalizer", () => {
  it("repairs broken headings, lists, blockquotes, tables, Chinese brackets, and emphasis spaces", () => {
    const messy = [
      "---",
      "title: Spring Security 笔记",
      "---",
      "#一、核心架构",
      "这是一段包含 ** 加粗文本 ** 和 == 高亮 == 以及 [官方文档]（https://spring.io/projects/spring-security）的说明。",
      "##1.1 过滤器链",
      "• 第一步认证",
      "-[ ] 待补充配置",
      "-[X] 已完成登录拦截",
      "1、UsernamePasswordAuthenticationFilter",
      "2.BasicAuthenticationFilter",
      ">注意：切勿在生产关闭 CSRF",
      "|过滤器|作用|",
      "|---|---|",
      "|CsrfFilter|防跨站请求伪造|",
      "",
      "",
      "",
      "```  JAVA ",
      "// 代码块内的 #注释 和 1.第一项 绝不能被误改",
      "int x = 1;",
      "```",
    ].join("\n");

    const repaired = formatMarkdownContent(messy);
    assert.equal(
      repaired,
      [
        "---",
        "title: Spring Security 笔记",
        "---",
        "",
        "# 一、核心架构",
        "",
        "这是一段包含 **加粗文本** 和 ==高亮== 以及 [官方文档](https://spring.io/projects/spring-security)的说明。",
        "",
        "## 1.1 过滤器链",
        "",
        "- 第一步认证",
        "- [ ] 待补充配置",
        "- [x] 已完成登录拦截",
        "1. UsernamePasswordAuthenticationFilter",
        "2. BasicAuthenticationFilter",
        "> 注意：切勿在生产关闭 CSRF",
        "",
        "| 过滤器 | 作用 |",
        "| --- | --- |",
        "| CsrfFilter | 防跨站请求伪造 |",
        "",
        "```java",
        "// 代码块内的 #注释 和 1.第一项 绝不能被误改",
        "int x = 1;",
        "```",
        "",
      ].join("\n")
    );
  });

  it("converts pasted web HTML tags to clean Markdown while preserving Typora zoom <img> tags", () => {
    const pastedHtml = [
      "<h2>快速上手</h2>",
      "<p>请参考 <a href=\"https://example.com/guide\"><strong>入门指南</strong></a> 与 <code>SecurityConfig</code>。</p>",
      "<ul><li>配置依赖</li><li>启动服务</li></ul>",
      "<img src=\"/tmp/plain.png\" alt=\"plain\">",
      "<img src=\"/tmp/zoomed.png\" alt=\"zoomed\" style=\"zoom:50%;\">",
    ].join("\n");

    const formattedSel = formatMarkdownContent(pastedHtml, { isSelection: true });
    assert.equal(
      formattedSel,
      [
        "## 快速上手",
        "",
        "请参考 [**入门指南**](https://example.com/guide) 与 `SecurityConfig`。",
        "",
        "- 配置依赖",
        "- 启动服务",
        "",
        "![plain](/tmp/plain.png)",
        '<img src="/tmp/zoomed.png" alt="zoomed" style="zoom:50%;">',
      ].join("\n")
    );
  });

  it("supports inline-only selection repair without injecting block newlines", () => {
    const fragment = "** 重点内容 ** 与 【链接】（https://markia.dev）";
    assert.equal(
      formatMarkdownContent(fragment, { isSelection: true, inlineOnly: true }),
      "**重点内容** 与 [链接](https://markia.dev)"
    );
  });

  it("parses GFM tables with alignments, escaped pipes, inline code pipes, and detects YAML frontmatter bounds", () => {
    const tbl = parseGfmTableLines([
      "| 字段 | 表达式 | 对齐 |",
      "| :--- | :---: | ---: |",
      "| a\\|b | `x | y` | **100** |",
    ]);
    assert.ok(tbl);
    assert.deepEqual(tbl.headers, ["字段", "表达式", "对齐"]);
    assert.deepEqual(tbl.alignments, ["left", "center", "right"]);
    assert.deepEqual(tbl.rows, [["a\\|b", "`x | y`", "**100**"]]);

    const stateWithFm = EditorState.create({
      doc: "---\ntitle: Demo\ntags: [a, b]\n---\n\n# 正文",
    });
    assert.equal(detectFrontmatterEndLine(stateWithFm.doc), 4);

    const stateWithoutFm = EditorState.create({
      doc: "# 无 Frontmatter\n\n---\n分割线",
    });
    assert.equal(detectFrontmatterEndLine(stateWithoutFm.doc), 0);
  });
});

describe("Lazy-loaded Mermaid SVG & LaTeX MathML renderers", () => {
  it("renders real-vault flowchart, bare-id graph LR, sequenceDiagram (nested alt/loop/Note), and classDiagram", () => {
    const flow = renderMermaidToSvg(`flowchart TD
      A[运营人员] --> B[选择知识范围\\n企业级/机器人级]
      B --> C{知识类型}
      C -->|FAQ| D[维护标准问/相似问/答案]
      C -->|文档| E[上传文档或URL导入]`);
    assert.equal(flow.diagramType, "flowchart");
    assert.ok(flow.svg.startsWith("<svg"));
    assert.ok(flow.svg.includes("运营人员"));
    assert.ok(flow.svg.includes("FAQ"));
    assert.ok(flow.svg.includes("<polygon"));

    const bareGraph = renderMermaidToSvg(`graph LR
      1,Collection-->2,Stream
      2,Stream-->3,一系列的流操作
      3,一系列的流操作-->4,collect方法`);
    assert.equal(bareGraph.diagramType, "flowchart");
    assert.ok(bareGraph.svg.includes("1,Collection"));
    assert.ok(bareGraph.svg.includes("collect方法"));

    const seq = renderMermaidToSvg(`sequenceDiagram
      participant U as 用户/机器人端
      participant P as 平台知识库模块
      Note over U, P: 统一问答时序
      U->>P: 提交问题文本
      P->>P: 本地标准化
      alt 命中知识库
        P-->>U: 返回知识答案
      else 未命中
        P-->>U: 大模型兜底
      end`);
    assert.equal(seq.diagramType, "sequence");
    assert.ok(seq.svg.includes("用户/机器人端"));
    assert.ok(seq.svg.includes("ALT"));
    assert.ok(seq.svg.includes("未命中"));

    const cls = renderMermaidToSvg(`classDiagram
      class Enterprise {
        +enterprise_id
        +name
      }
      class Robot {
        +robot_id
        +open()
      }
      Enterprise "1" --> "*" Robot : owns`);
    assert.equal(cls.diagramType, "class");
    assert.ok(cls.svg.includes("Enterprise"));
    assert.ok(cls.svg.includes("+enterprise_id"));
    assert.ok(cls.svg.includes("+open()"));
  });

  it("compiles LaTeX fractions, roots, sums, integrals, Greek letters, and matrices into W3C MathML", () => {
    const inlineMath = compileLatexToMathML("E = mc^2 + \\frac{\\alpha_1}{\\sqrt{1 - v^2}}", false);
    assert.ok(inlineMath.includes('display="inline"'));
    assert.ok(inlineMath.includes("<mfrac>"));
    assert.ok(inlineMath.includes("<msqrt>"));
    assert.ok(inlineMath.includes("<mi>α</mi>"));

    const displayMath = compileLatexToMathML(
      "\\sum_{i=1}^{n} x_i = \\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}",
      true
    );
    assert.ok(displayMath.includes('display="block"'));
    assert.ok(displayMath.includes("<munderover>"));
    assert.ok(displayMath.includes("<mtable>"));
  });
});

describe("Wikilink [[Note#Heading]] & #tag autocomplete trigger & ranking", () => {
  it("detects [[Note, [[Note#Heading, and #tag while ignoring ATX headings and escaped brackets", () => {
    const wiki = detectMarkdownAutocompleteTrigger("参考 [[SpringSec", 14);
    assert.deepEqual(wiki, {
      kind: "wikilink",
      replaceFromOffset: 5,
      replaceToOffset: 14,
      query: "SpringSec",
    });

    const heading = detectMarkdownAutocompleteTrigger("详见 [[SpringSecurity#过滤器", 23);
    assert.deepEqual(heading, {
      kind: "wiki_heading",
      noteTarget: "SpringSecurity",
      replaceFromOffset: 20,
      replaceToOffset: 23,
      query: "过滤器",
    });

    // Bare `#` at column 0 must NOT trigger tag popup (user might type `# Heading`)
    assert.equal(detectMarkdownAutocompleteTrigger("#", 1), null);
    assert.equal(detectMarkdownAutocompleteTrigger("# 一级标题", 6), null);

    // Inline `#tag` after space or non-empty `#sec` at column 0 triggers tag popup
    const tag0 = detectMarkdownAutocompleteTrigger("#sec", 4);
    assert.deepEqual(tag0, {
      kind: "tag",
      replaceFromOffset: 1,
      replaceToOffset: 4,
      query: "sec",
    });

    const tagMid = detectMarkdownAutocompleteTrigger("归档至 #架构", 7);
    assert.deepEqual(tagMid, {
      kind: "tag",
      replaceFromOffset: 5,
      replaceToOffset: 7,
      query: "架构",
    });

    // Escaped `\[[` must not trigger
    assert.equal(detectMarkdownAutocompleteTrigger("\\[[not-a-link", 13), null);
  });

  it("ranks stem prefix matches above title/body matches and prioritizes frequent tags", () => {
    const rankedNotes = rankNoteCompletions(
      [
        { path: "archive/OldSpringNote.md", title: "旧文档" },
        { path: "backend/SpringSecurity.md", title: "OAuth2 认证" },
        { path: "backend/SpringBoot.md", title: "自动装配" },
      ],
      "SpringS"
    );
    assert.equal(rankedNotes[0].path, "backend/SpringSecurity.md");

    const rankedTags = rankTagCompletions(
      [
        { name: "spring-cloud", noteCount: 2 },
        { name: "security", noteCount: 12 },
        { name: "secops", noteCount: 3 },
      ],
      "sec"
    );
    assert.equal(rankedTags[0].name, "security");
    assert.equal(rankedTags[1].name, "secops");
  });
});
