export type SidebarSortMode = "name-asc" | "updated-desc";

/** Extract filename without `.md` extension from a Vault-relative POSIX path. */
export function fileStemFromPath(path: string): string {
  const base = path.split("/").pop() ?? path;
  return base.replace(/\.md$/i, "");
}

/** True when the note's parsed frontmatter/`# H1` title differs from its filename stem. */
export function hasDistinctHeadingTitle(path: string, title: string): boolean {
  const stem = fileStemFromPath(path).trim().toLowerCase();
  const cleanTitle = title.trim().toLowerCase();
  return cleanTitle.length > 0 && cleanTitle !== stem;
}

/** Tooltip text displaying relative path and distinct inner heading title if present. */
export function noteHoverTooltip(path: string, title: string): string {
  return hasDistinctHeadingTitle(path, title) ? `${path}\n正文标题：${title}` : path;
}
