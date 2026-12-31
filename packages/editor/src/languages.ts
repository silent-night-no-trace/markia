import { css } from "@codemirror/lang-css";
import { html } from "@codemirror/lang-html";
import { javascript } from "@codemirror/lang-javascript";
import { markdownLanguage } from "@codemirror/lang-markdown";
import { LanguageDescription, LanguageSupport, StreamLanguage } from "@codemirror/language";

/**
 * Curated lazy-loaded fenced-code language registry.
 *
 * `@codemirror/lang-markdown` already bundles HTML/CSS/JS/Markdown statically,
 * while all other languages load on demand via dynamic `import()` to keep cold start < 0.5s.
 */
export const curatedCodeLanguages: LanguageDescription[] = [
  LanguageDescription.of({
    name: "JavaScript",
    alias: ["js", "mjs", "cjs", "javascript"],
    support: javascript(),
  }),
  LanguageDescription.of({
    name: "TypeScript",
    alias: ["ts", "mts", "cts", "typescript"],
    support: javascript({ typescript: true }),
  }),
  LanguageDescription.of({
    name: "JSX",
    alias: ["jsx"],
    support: javascript({ jsx: true }),
  }),
  LanguageDescription.of({
    name: "TSX",
    alias: ["tsx"],
    support: javascript({ jsx: true, typescript: true }),
  }),
  LanguageDescription.of({
    name: "HTML",
    alias: ["html", "htm", "svelte", "vue"],
    support: html(),
  }),
  LanguageDescription.of({
    name: "CSS",
    alias: ["css", "scss", "less"],
    support: css(),
  }),
  LanguageDescription.of({
    name: "Markdown",
    alias: ["md", "markdown"],
    support: new LanguageSupport(markdownLanguage),
  }),
  LanguageDescription.of({
    name: "Java",
    alias: ["java"],
    load: () => import("@codemirror/lang-java").then((m) => m.java()),
  }),
  LanguageDescription.of({
    name: "XML",
    alias: ["xml", "svg", "pom", "xhtml", "xsd", "plist", "fxml"],
    load: () => import("@codemirror/lang-xml").then((m) => m.xml()),
  }),
  LanguageDescription.of({
    name: "SQL",
    alias: ["sql", "sqlite", "mysql", "pgsql", "postgresql", "plsql", "hive", "doris"],
    load: () => import("@codemirror/lang-sql").then((m) => m.sql()),
  }),
  LanguageDescription.of({
    name: "Shell",
    alias: ["sh", "bash", "zsh", "shell", "terminal", "console", "linux", "shel"],
    load: () =>
      import("@codemirror/legacy-modes/mode/shell").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.shell))
      ),
  }),
  LanguageDescription.of({
    name: "YAML",
    alias: ["yaml", "yml"],
    load: () => import("@codemirror/lang-yaml").then((m) => m.yaml()),
  }),
  LanguageDescription.of({
    name: "JSON",
    alias: ["json", "jsonc", "jsonl"],
    load: () => import("@codemirror/lang-json").then((m) => m.json()),
  }),
  LanguageDescription.of({
    name: "Properties",
    alias: ["properties", "ini", "conf", "cfg", "factories", "env"],
    load: () =>
      import("@codemirror/legacy-modes/mode/properties").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.properties))
      ),
  }),
  LanguageDescription.of({
    name: "Dockerfile",
    alias: ["dockerfile", "docker"],
    load: () =>
      import("@codemirror/legacy-modes/mode/dockerfile").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.dockerFile))
      ),
  }),
  LanguageDescription.of({
    name: "Rust",
    alias: ["rs", "rust"],
    load: () => import("@codemirror/lang-rust").then((m) => m.rust()),
  }),
  LanguageDescription.of({
    name: "Python",
    alias: ["py", "python"],
    load: () => import("@codemirror/lang-python").then((m) => m.python()),
  }),
  LanguageDescription.of({
    name: "Go",
    alias: ["go", "golang"],
    load: () => import("@codemirror/lang-go").then((m) => m.go()),
  }),
  LanguageDescription.of({
    name: "C++",
    alias: ["c", "cpp", "c++", "cc", "cxx", "h", "hpp"],
    load: () => import("@codemirror/lang-cpp").then((m) => m.cpp()),
  }),
  LanguageDescription.of({
    name: "Kotlin",
    alias: ["kotlin", "kt", "kts"],
    load: () =>
      import("@codemirror/legacy-modes/mode/clike").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.kotlin))
      ),
  }),
  LanguageDescription.of({
    name: "Scala",
    alias: ["scala"],
    load: () =>
      import("@codemirror/legacy-modes/mode/clike").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.scala))
      ),
  }),
  LanguageDescription.of({
    name: "C#",
    alias: ["csharp", "cs", "c#"],
    load: () =>
      import("@codemirror/legacy-modes/mode/clike").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.csharp))
      ),
  }),
  LanguageDescription.of({
    name: "Groovy",
    alias: ["groovy", "gradle"],
    load: () =>
      import("@codemirror/legacy-modes/mode/groovy").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.groovy))
      ),
  }),
  LanguageDescription.of({
    name: "TOML",
    alias: ["toml"],
    load: () =>
      import("@codemirror/legacy-modes/mode/toml").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.toml))
      ),
  }),
  LanguageDescription.of({
    name: "Nginx",
    alias: ["nginx"],
    load: () =>
      import("@codemirror/legacy-modes/mode/nginx").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.nginx))
      ),
  }),
  LanguageDescription.of({
    name: "Protobuf",
    alias: ["proto", "protobuf"],
    load: () =>
      import("@codemirror/legacy-modes/mode/protobuf").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.protobuf))
      ),
  }),
  LanguageDescription.of({
    name: "PowerShell",
    alias: ["powershell", "ps1", "pwsh"],
    load: () =>
      import("@codemirror/legacy-modes/mode/powershell").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.powerShell))
      ),
  }),
  LanguageDescription.of({
    name: "Lua",
    alias: ["lua"],
    load: () =>
      import("@codemirror/legacy-modes/mode/lua").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.lua))
      ),
  }),
  LanguageDescription.of({
    name: "Ruby",
    alias: ["rb", "ruby"],
    load: () =>
      import("@codemirror/legacy-modes/mode/ruby").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.ruby))
      ),
  }),
  LanguageDescription.of({
    name: "Swift",
    alias: ["swift"],
    load: () =>
      import("@codemirror/legacy-modes/mode/swift").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.swift))
      ),
  }),
  LanguageDescription.of({
    name: "Verilog",
    alias: ["verilog", "sv"],
    load: () =>
      import("@codemirror/legacy-modes/mode/verilog").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.verilog))
      ),
  }),
  LanguageDescription.of({
    name: "CMake",
    alias: ["cmake"],
    load: () =>
      import("@codemirror/legacy-modes/mode/cmake").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.cmake))
      ),
  }),
  LanguageDescription.of({
    name: "Diff",
    alias: ["diff", "patch"],
    load: () =>
      import("@codemirror/legacy-modes/mode/diff").then(
        (m) => new LanguageSupport(StreamLanguage.define(m.diff))
      ),
  }),
];
