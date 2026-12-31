use chrono::Local;
use markia_core::{upsert_frontmatter_tags, DocumentSummary, Vault};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// Create (on first demand) or toggle the Spotlight-style floating Quick Capture HUD window.
pub fn toggle_quick_capture_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("quick-capture") {
        let is_vis = win.is_visible().unwrap_or(false);
        let is_foc = win.is_focused().unwrap_or(false);
        if is_vis && is_foc {
            let _ = win.hide();
        } else {
            let _ = win.unminimize();
            let _ = win.center();
            let _ = win.show();
            let _ = win.set_focus();
            let _ = win.emit("quick-capture-focus", ());
        }
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(
        app,
        "quick-capture",
        WebviewUrl::App("index.html?window=quick-capture".into()),
    )
    .title("Markia 悬浮速记")
    .inner_size(560.0, 315.0)
    .min_inner_size(420.0, 245.0)
    .resizable(true)
    .always_on_top(true)
    .center()
    .focused(true)
    .build()
    .map_err(|e| e.to_string())?;

    let win_clone = win.clone();
    win.on_window_event(move |event| {
        // Intercept window close button so re-opening the HUD takes < 5 ms
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = win_clone.hide();
        }
    });

    Ok(())
}

pub fn hide_quick_capture_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("quick-capture") {
        let _ = win.hide();
    }
}

/// Persist a quick capture note either by appending to `daily/YYYY-MM-DD.md` (`mode == "daily"`)
/// or creating a dedicated timestamped note in `inbox/` (`mode == "inbox"`).
pub fn save_quick_capture_to_vault(
    vault: &Vault,
    raw_content: &str,
    mode: &str,
    raw_tags: &[String],
) -> Result<DocumentSummary, String> {
    let body = raw_content.trim();
    if body.is_empty() {
        return Err("速记内容不能为空".to_string());
    }

    let clean_tags: Vec<String> = raw_tags
        .iter()
        .map(|t| t.trim().trim_start_matches('#').trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();

    let now = Local::now();

    if mode == "daily" {
        let date_str = now.format("%Y-%m-%d").to_string();
        let time_str = now.format("%H:%M").to_string();
        let daily_path = format!("daily/{}.md", date_str);

        let mut existing = vault
            .read_note(&daily_path)
            .unwrap_or_else(|_| format!("# {} 日记\n", date_str));

        if !existing.ends_with('\n') {
            existing.push('\n');
        }
        let inline_tags = if clean_tags.is_empty() {
            String::new()
        } else {
            format!(
                " {}",
                clean_tags
                    .iter()
                    .map(|t| format!("#{}", t))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        };
        existing.push_str(&format!("\n### {}{}\n\n{}\n", time_str, inline_tags, body));
        return vault
            .write_note(&daily_path, &existing)
            .map_err(|e| e.to_string());
    }

    // Default: standalone note in `inbox/`
    let base_stamp = now.format("%Y%m%d-%H%M%S").to_string();
    let title_stamp = now.format("%Y-%m-%d %H:%M").to_string();
    let mut rel_path = format!("inbox/quick-{}.md", base_stamp);
    let mut seq = 1usize;
    while vault
        .storage()
        .stat_file(&rel_path)
        .ok()
        .flatten()
        .is_some()
    {
        seq += 1;
        rel_path = format!("inbox/quick-{}-{}.md", base_stamp, seq);
    }

    let has_heading = body.starts_with("# ") || body.starts_with("## ");
    let mut markdown = if has_heading {
        format!("{}\n", body)
    } else {
        format!("# 速记 {}\n\n{}\n", title_stamp, body)
    };

    if !clean_tags.is_empty() {
        markdown = upsert_frontmatter_tags(&markdown, &clean_tags);
    }

    vault
        .write_note(&rel_path, &markdown)
        .map_err(|e| e.to_string())
}
