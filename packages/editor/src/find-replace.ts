import {
  type EditorState,
  type Extension,
  type Range,
  StateEffect,
  StateField,
} from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView } from "@codemirror/view";

export interface FindMatchSummary {
  current: number;
  total: number;
}

interface SearchSpec {
  query: string;
  caseSensitive: boolean;
  activeIndex: number;
}

interface SearchFieldValue {
  query: string;
  caseSensitive: boolean;
  matches: Array<{ from: number; to: number }>;
  activeIndex: number;
  decorations: DecorationSet;
}

const MAX_HIGHLIGHTED_MATCHES = 2500;

const setSearchSpecEffect = StateEffect.define<SearchSpec>();

function computeMatches(
  docText: string,
  query: string,
  caseSensitive: boolean
): Array<{ from: number; to: number }> {
  if (!query) return [];
  const haystack = caseSensitive ? docText : docText.toLowerCase();
  const needle = caseSensitive ? query : query.toLowerCase();
  if (!needle) return [];

  const matches: Array<{ from: number; to: number }> = [];
  let idx = 0;
  while (idx <= haystack.length - needle.length && matches.length < MAX_HIGHLIGHTED_MATCHES) {
    const found = haystack.indexOf(needle, idx);
    if (found === -1) break;
    matches.push({ from: found, to: found + needle.length });
    idx = found + Math.max(1, needle.length);
  }
  return matches;
}

function buildSearchState(
  state: EditorState,
  query: string,
  caseSensitive: boolean,
  preferredIndex: number
): SearchFieldValue {
  if (!query) {
    return {
      query: "",
      caseSensitive,
      matches: [],
      activeIndex: -1,
      decorations: Decoration.none,
    };
  }
  const matches = computeMatches(state.doc.toString(), query, caseSensitive);
  if (matches.length === 0) {
    return {
      query,
      caseSensitive,
      matches: [],
      activeIndex: -1,
      decorations: Decoration.none,
    };
  }

  let activeIndex = preferredIndex;
  if (activeIndex < 0 || activeIndex >= matches.length) {
    const head = state.selection.main.from;
    const firstAtOrAfter = matches.findIndex((m) => m.from >= head);
    activeIndex = firstAtOrAfter !== -1 ? firstAtOrAfter : 0;
  }

  const passiveDeco = Decoration.mark({ class: "on-find-match" });
  const activeDeco = Decoration.mark({ class: "on-find-match-active" });
  const ranges: Range<Decoration>[] = matches.map((m, i) =>
    (i === activeIndex ? activeDeco : passiveDeco).range(m.from, m.to)
  );

  return {
    query,
    caseSensitive,
    matches,
    activeIndex,
    decorations: Decoration.set(ranges, true),
  };
}

const searchField = StateField.define<SearchFieldValue>({
  create() {
    return {
      query: "",
      caseSensitive: false,
      matches: [],
      activeIndex: -1,
      decorations: Decoration.none,
    };
  },
  update(prev, tr) {
    for (const effect of tr.effects) {
      if (effect.is(setSearchSpecEffect)) {
        return buildSearchState(
          tr.state,
          effect.value.query,
          effect.value.caseSensitive,
          effect.value.activeIndex
        );
      }
    }
    if (tr.docChanged && prev.query) {
      return buildSearchState(tr.state, prev.query, prev.caseSensitive, prev.activeIndex);
    }
    return prev;
  },
  provide: (f) => EditorView.decorations.from(f, (v) => v.decorations),
});

const searchHighlightTheme = EditorView.baseTheme({
  ".on-find-match": {
    backgroundColor: "rgba(250, 204, 21, 0.32)",
    borderRadius: "2px",
  },
  ".on-find-match-active": {
    backgroundColor: "rgba(249, 115, 22, 0.52)",
    outline: "1.5px solid var(--accent)",
    borderRadius: "2px",
  },
});

export function findReplaceExtension(): Extension {
  return [searchField, searchHighlightTheme];
}

function summaryFromField(val: SearchFieldValue): FindMatchSummary {
  return {
    current: val.matches.length === 0 ? 0 : val.activeIndex + 1,
    total: val.matches.length,
  };
}

function scrollActiveMatchIntoView(view: EditorView) {
  const val = view.state.field(searchField, false);
  if (!val || val.activeIndex < 0 || val.activeIndex >= val.matches.length) return;
  const target = val.matches[val.activeIndex];
  view.dispatch({
    selection: { anchor: target.from, head: target.to },
    effects: EditorView.scrollIntoView(target.from, { y: "center" }),
  });
}

export function setEditorFindQuery(
  view: EditorView,
  query: string,
  caseSensitive = false
): FindMatchSummary {
  view.dispatch({
    effects: setSearchSpecEffect.of({ query, caseSensitive, activeIndex: -1 }),
  });
  const val = view.state.field(searchField);
  if (val.matches.length > 0) {
    const target = val.matches[val.activeIndex];
    view.dispatch({
      effects: EditorView.scrollIntoView(target.from, { y: "center" }),
    });
  }
  return summaryFromField(val);
}

export function stepEditorFindMatch(view: EditorView, delta: 1 | -1): FindMatchSummary {
  const prev = view.state.field(searchField);
  if (!prev.query || prev.matches.length === 0) {
    return { current: 0, total: 0 };
  }
  const nextIdx = (prev.activeIndex + delta + prev.matches.length) % prev.matches.length;
  view.dispatch({
    effects: setSearchSpecEffect.of({
      query: prev.query,
      caseSensitive: prev.caseSensitive,
      activeIndex: nextIdx,
    }),
  });
  scrollActiveMatchIntoView(view);
  return summaryFromField(view.state.field(searchField));
}

export function replaceCurrentFindMatch(
  view: EditorView,
  replacement: string
): FindMatchSummary {
  const prev = view.state.field(searchField);
  if (!prev.query || prev.matches.length === 0 || prev.activeIndex < 0) {
    return { current: 0, total: 0 };
  }
  const match = prev.matches[prev.activeIndex];
  view.dispatch({
    changes: { from: match.from, to: match.to, insert: replacement },
  });
  scrollActiveMatchIntoView(view);
  return summaryFromField(view.state.field(searchField));
}

export function replaceAllFindMatches(view: EditorView, replacement: string): number {
  const prev = view.state.field(searchField);
  if (!prev.query || prev.matches.length === 0) return 0;
  const count = prev.matches.length;
  const changes = prev.matches.map((m) => ({
    from: m.from,
    to: m.to,
    insert: replacement,
  }));
  view.dispatch({ changes });
  return count;
}

export function clearEditorFind(view: EditorView): void {
  view.dispatch({
    effects: setSearchSpecEffect.of({ query: "", caseSensitive: false, activeIndex: -1 }),
  });
}
