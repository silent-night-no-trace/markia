use serde::Deserialize;
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    App, Emitter, Manager,
};

use crate::focus_main_window;

#[derive(Clone)]
pub struct NativeMenuHandles {
    pub theme_mode_system: CheckMenuItem<tauri::Wry>,
    pub theme_mode_light: CheckMenuItem<tauri::Wry>,
    pub theme_mode_dark: CheckMenuItem<tauri::Wry>,
    pub preset_github: CheckMenuItem<tauri::Wry>,
    pub preset_newsprint: CheckMenuItem<tauri::Wry>,
    pub preset_night: CheckMenuItem<tauri::Wry>,
    pub preset_pixyll: CheckMenuItem<tauri::Wry>,
    pub preset_nord: CheckMenuItem<tauri::Wry>,
    pub preset_solarized: CheckMenuItem<tauri::Wry>,
    pub view_source: CheckMenuItem<tauri::Wry>,
    pub view_focus: CheckMenuItem<tauri::Wry>,
    pub view_typewriter: CheckMenuItem<tauri::Wry>,
    pub view_sidebar: CheckMenuItem<tauri::Wry>,
    pub view_inspector: CheckMenuItem<tauri::Wry>,
    pub width_standard: CheckMenuItem<tauri::Wry>,
    pub width_wide: CheckMenuItem<tauri::Wry>,
    pub width_full: CheckMenuItem<tauri::Wry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMenuStatePayload {
    pub theme_mode: String,
    pub theme_preset: String,
    pub source_mode: bool,
    pub focus_mode: bool,
    pub typewriter_mode: bool,
    pub show_sidebar: bool,
    pub show_inspector: bool,
    pub editor_width_mode: String,
}

impl NativeMenuHandles {
    pub fn apply(&self, s: &NativeMenuStatePayload) {
        let _ = self.theme_mode_system.set_checked(s.theme_mode == "system");
        let _ = self.theme_mode_light.set_checked(s.theme_mode == "light");
        let _ = self.theme_mode_dark.set_checked(s.theme_mode == "dark");

        let _ = self.preset_github.set_checked(s.theme_preset == "github");
        let _ = self.preset_newsprint.set_checked(s.theme_preset == "newsprint");
        let _ = self.preset_night.set_checked(s.theme_preset == "night");
        let _ = self.preset_pixyll.set_checked(s.theme_preset == "pixyll");
        let _ = self.preset_nord.set_checked(s.theme_preset == "nord");
        let _ = self.preset_solarized.set_checked(s.theme_preset == "solarized");

        let _ = self.view_source.set_checked(s.source_mode);
        let _ = self.view_focus.set_checked(s.focus_mode);
        let _ = self.view_typewriter.set_checked(s.typewriter_mode);
        let _ = self.view_sidebar.set_checked(s.show_sidebar);
        let _ = self.view_inspector.set_checked(s.show_inspector);

        let _ = self.width_standard.set_checked(s.editor_width_mode == "standard");
        let _ = self.width_wide.set_checked(s.editor_width_mode == "wide");
        let _ = self.width_full.set_checked(s.editor_width_mode == "full");
    }
}

/// Build and attach the native OS menu bar (macOS top screen menu bar / Windows & Linux window menu),
/// mirroring Markia's Typora-inspired `文件 / 编辑 / 段落 / 格式 / 显示 / 主题 / 帮助` hierarchy.
pub fn setup_app_menu(app: &App) -> tauri::Result<()> {
    let sep = || PredefinedMenuItem::separator(app);

    // 1. macOS Application Submenu
    #[cfg(target_os = "macos")]
    let app_submenu = {
        let about = PredefinedMenuItem::about(app, Some("关于 Markia"), None)?;
        let prefs = MenuItem::with_id(app, "app.settings", "偏好设置...", true, Some("CmdOrCtrl+,"))?;
        let services = PredefinedMenuItem::services(app, Some("服务"))?;
        let hide = PredefinedMenuItem::hide(app, Some("隐藏 Markia"))?;
        let hide_others = PredefinedMenuItem::hide_others(app, Some("隐藏其他"))?;
        let show_all = PredefinedMenuItem::show_all(app, Some("全部显示"))?;
        let quit = MenuItem::with_id(app, "app.quit", "退出 Markia", true, Some("CmdOrCtrl+Q"))?;

        Submenu::with_items(
            app,
            "Markia",
            true,
            &[
                &about,
                &sep()?,
                &prefs,
                &sep()?,
                &services,
                &sep()?,
                &hide,
                &hide_others,
                &show_all,
                &sep()?,
                &quit,
            ],
        )?
    };

    // 2. 文件 (File)
    let f_new = MenuItem::with_id(app, "file.new_note", "新建笔记", true, Some("CmdOrCtrl+N"))?;
    let f_quick = MenuItem::with_id(app, "file.quick_capture", "快速速记", true, Some("CmdOrCtrl+Shift+N"))?;
    let f_quick_hud = MenuItem::with_id(app, "file.quick_capture_hud", "悬浮速记小窗", true, Some("CmdOrCtrl+Alt+N"))?;
    let f_daily = MenuItem::with_id(app, "file.daily_note", "打开今日日记", true, Some("CmdOrCtrl+Alt+D"))?;
    let f_vault = MenuItem::with_id(app, "file.switch_vault", "切换本地笔记目录...", true, Some("CmdOrCtrl+O"))?;
    let f_save = MenuItem::with_id(app, "file.save", "保存", true, Some("CmdOrCtrl+S"))?;
    let f_rename = MenuItem::with_id(app, "file.rename_note", "重命名当前笔记...", true, None::<&str>)?;
    let f_delete = MenuItem::with_id(app, "file.delete_note", "删除当前笔记...", true, None::<&str>)?;
    let f_sync = MenuItem::with_id(app, "file.sync_now", "立即执行云同步", true, None::<&str>)?;
    let f_print = MenuItem::with_id(app, "file.print", "打印 / 导出 PDF...", true, None::<&str>)?;
    #[cfg(not(target_os = "macos"))]
    let f_settings = MenuItem::with_id(app, "app.settings", "设置...", true, Some("CmdOrCtrl+,"))?;

    #[cfg(target_os = "macos")]
    let file_submenu = Submenu::with_items(
        app,
        "文件",
        true,
        &[
            &f_new,
            &f_quick,
            &f_quick_hud,
            &f_daily,
            &sep()?,
            &f_vault,
            &f_save,
            &f_rename,
            &f_delete,
            &sep()?,
            &f_sync,
            &f_print,
        ],
    )?;

    #[cfg(not(target_os = "macos"))]
    let file_submenu = Submenu::with_items(
        app,
        "文件",
        true,
        &[
            &f_new,
            &f_quick,
            &f_quick_hud,
            &f_daily,
            &sep()?,
            &f_vault,
            &f_save,
            &f_rename,
            &f_delete,
            &sep()?,
            &f_sync,
            &f_print,
            &sep()?,
            &f_settings,
        ],
    )?;

    // 3. 编辑 (Edit) — keep PredefinedMenuItem for OS clipboard/undo so inputs & modals work natively
    let e_undo = PredefinedMenuItem::undo(app, Some("撤销"))?;
    let e_redo = PredefinedMenuItem::redo(app, Some("重做"))?;
    let e_cut = PredefinedMenuItem::cut(app, Some("剪切"))?;
    let e_copy = PredefinedMenuItem::copy(app, Some("复制"))?;
    let e_paste = PredefinedMenuItem::paste(app, Some("粘贴"))?;
    let e_select_all = PredefinedMenuItem::select_all(app, Some("全选"))?;
    let e_find = MenuItem::with_id(app, "edit.find", "页内查找...", true, Some("CmdOrCtrl+F"))?;
    let e_replace = MenuItem::with_id(app, "edit.find_replace", "查找与替换...", true, Some("CmdOrCtrl+Alt+F"))?;
    let e_fmt_md = MenuItem::with_id(
        app,
        "edit.format_markdown",
        "修复 Markdown 格式（选中或全文）",
        true,
        Some("Alt+Shift+F"),
    )?;
    let e_fmt_md_doc = MenuItem::with_id(
        app,
        "edit.format_markdown_doc",
        "修复全文 Markdown 格式",
        true,
        None::<&str>,
    )?;
    let e_archive_img = MenuItem::with_id(
        app,
        "edit.archive_external_images",
        "将本篇外部图片一键归档至 .assets",
        true,
        None::<&str>,
    )?;
    let e_img_settings = MenuItem::with_id(
        app,
        "app.settings",
        "图片默认存储目录偏好...",
        true,
        None::<&str>,
    )?;
    let img_tools_sub = Submenu::with_items(
        app,
        "图片工具",
        true,
        &[&e_archive_img, &e_img_settings],
    )?;

    let edit_submenu = Submenu::with_items(
        app,
        "编辑",
        true,
        &[
            &e_undo,
            &e_redo,
            &sep()?,
            &e_cut,
            &e_copy,
            &e_paste,
            &e_select_all,
            &sep()?,
            &e_find,
            &e_replace,
            &sep()?,
            &e_fmt_md,
            &e_fmt_md_doc,
            &sep()?,
            &img_tools_sub,
        ],
    )?;

    // 4. 段落 (Paragraph)
    let p_h1 = MenuItem::with_id(app, "para.h1", "一级标题", true, Some("CmdOrCtrl+1"))?;
    let p_h2 = MenuItem::with_id(app, "para.h2", "二级标题", true, Some("CmdOrCtrl+2"))?;
    let p_h3 = MenuItem::with_id(app, "para.h3", "三级标题", true, Some("CmdOrCtrl+3"))?;
    let p_h4 = MenuItem::with_id(app, "para.h4", "四级标题", true, Some("CmdOrCtrl+4"))?;
    let p_h5 = MenuItem::with_id(app, "para.h5", "五级标题", true, Some("CmdOrCtrl+5"))?;
    let p_h6 = MenuItem::with_id(app, "para.h6", "六级标题", true, Some("CmdOrCtrl+6"))?;
    let p_body = MenuItem::with_id(app, "para.paragraph", "正文段落", true, Some("CmdOrCtrl+0"))?;
    let p_promote = MenuItem::with_id(app, "para.promote", "提升标题级别", true, Some("CmdOrCtrl+="))?;
    let p_demote = MenuItem::with_id(app, "para.demote", "降低标题级别", true, Some("CmdOrCtrl+-"))?;
    let p_table = MenuItem::with_id(app, "para.table", "插入表格", true, Some("CmdOrCtrl+Alt+T"))?;
    let p_code = MenuItem::with_id(app, "para.code_block", "代码块", true, Some("CmdOrCtrl+Alt+C"))?;
    let p_math = MenuItem::with_id(app, "para.math_block", "公式块", true, Some("CmdOrCtrl+Alt+M"))?;
    let p_quote = MenuItem::with_id(app, "para.blockquote", "引用块", true, Some("CmdOrCtrl+Alt+Q"))?;
    let p_ol = MenuItem::with_id(app, "para.ordered_list", "有序列表", true, Some("CmdOrCtrl+Alt+O"))?;
    let p_ul = MenuItem::with_id(app, "para.bullet_list", "无序列表", true, Some("CmdOrCtrl+Alt+U"))?;
    let p_task = MenuItem::with_id(app, "para.task_list", "任务列表", true, Some("CmdOrCtrl+Alt+X"))?;
    let p_task_toggle = MenuItem::with_id(app, "para.task_toggle", "切换任务完成状态", true, None::<&str>)?;
    let p_hr = MenuItem::with_id(app, "para.hr", "水平分割线", true, Some("CmdOrCtrl+Alt+-"))?;

    let paragraph_submenu = Submenu::with_items(
        app,
        "段落",
        true,
        &[
            &p_h1,
            &p_h2,
            &p_h3,
            &p_h4,
            &p_h5,
            &p_h6,
            &p_body,
            &sep()?,
            &p_promote,
            &p_demote,
            &sep()?,
            &p_table,
            &p_code,
            &p_math,
            &p_quote,
            &sep()?,
            &p_ol,
            &p_ul,
            &p_task,
            &p_task_toggle,
            &sep()?,
            &p_hr,
        ],
    )?;

    // 5. 格式 (Format)
    let fmt_bold = MenuItem::with_id(app, "fmt.bold", "加粗", true, Some("CmdOrCtrl+B"))?;
    let fmt_italic = MenuItem::with_id(app, "fmt.italic", "斜体", true, Some("CmdOrCtrl+I"))?;
    let fmt_underline = MenuItem::with_id(app, "fmt.underline", "下划线", true, Some("CmdOrCtrl+U"))?;
    let fmt_code = MenuItem::with_id(app, "fmt.inline_code", "行内代码", true, Some("CmdOrCtrl+Shift+`"))?;
    let fmt_strike = MenuItem::with_id(app, "fmt.strikethrough", "删除线", true, Some("CmdOrCtrl+Shift+X"))?;
    let fmt_hl = MenuItem::with_id(app, "fmt.highlight", "高亮 (==...==)", true, Some("CmdOrCtrl+Shift+H"))?;
    let fmt_link = MenuItem::with_id(app, "fmt.hyperlink", "超链接", true, Some("CmdOrCtrl+K"))?;
    let fmt_wiki = MenuItem::with_id(app, "fmt.wikilink", "双链引用 ([[...]])", true, Some("CmdOrCtrl+Alt+L"))?;
    let fmt_img = MenuItem::with_id(app, "fmt.insert_local_image", "插入本地图片...", true, Some("CmdOrCtrl+Shift+I"))?;
    let fmt_clear = MenuItem::with_id(app, "fmt.clear", "清除行内样式", true, Some("CmdOrCtrl+\\"))?;
    let fmt_repair = MenuItem::with_id(
        app,
        "edit.format_markdown",
        "修复为规范 Markdown 格式",
        true,
        None::<&str>,
    )?;

    let format_submenu = Submenu::with_items(
        app,
        "格式",
        true,
        &[
            &fmt_bold,
            &fmt_italic,
            &fmt_underline,
            &fmt_code,
            &fmt_strike,
            &fmt_hl,
            &sep()?,
            &fmt_link,
            &fmt_wiki,
            &fmt_img,
            &sep()?,
            &fmt_clear,
            &fmt_repair,
        ],
    )?;

    // 6. 显示 (View)
    let v_palette = MenuItem::with_id(app, "view.command_palette", "全局命令面板", true, Some("CmdOrCtrl+P"))?;
    let v_graph = MenuItem::with_id(app, "view.knowledge_graph", "双链知识图谱", true, Some("CmdOrCtrl+G"))?;
    let v_source = CheckMenuItem::with_id(app, "view.source_mode", "源代码模式", true, false, Some("CmdOrCtrl+/"))?;
    let v_focus = CheckMenuItem::with_id(app, "view.focus_mode", "专注模式", true, false, Some("F8"))?;
    let v_typewriter = CheckMenuItem::with_id(app, "view.typewriter_mode", "打字机模式", true, false, Some("F9"))?;
    let v_sidebar = CheckMenuItem::with_id(app, "view.toggle_sidebar", "显示左侧文件树", true, true, Some("CmdOrCtrl+Shift+L"))?;
    let v_inspector = CheckMenuItem::with_id(app, "view.toggle_inspector", "显示右侧信息栏", true, true, Some("CmdOrCtrl+Shift+R"))?;
    let v_w_std = CheckMenuItem::with_id(app, "view.width.standard", "标准阅读宽度 (740px)", true, true, None::<&str>)?;
    let v_w_wide = CheckMenuItem::with_id(app, "view.width.wide", "宽屏技术文档 (980px)", true, false, None::<&str>)?;
    let v_w_full = CheckMenuItem::with_id(app, "view.width.full", "全宽自适应 (100%)", true, false, None::<&str>)?;
    let v_width_sub = Submenu::with_items(
        app,
        "编辑区页面宽度",
        true,
        &[&v_w_std, &v_w_wide, &v_w_full],
    )?;
    let v_zin = MenuItem::with_id(app, "view.zoom_in", "放大正文字号", true, None::<&str>)?;
    let v_zout = MenuItem::with_id(app, "view.zoom_out", "缩小正文字号", true, None::<&str>)?;
    let v_zreset = MenuItem::with_id(app, "view.zoom_reset", "重置正文字号", true, None::<&str>)?;

    let view_submenu = Submenu::with_items(
        app,
        "显示",
        true,
        &[
            &v_palette,
            &v_graph,
            &sep()?,
            &v_source,
            &v_focus,
            &v_typewriter,
            &sep()?,
            &v_sidebar,
            &v_inspector,
            &v_width_sub,
            &sep()?,
            &v_zin,
            &v_zout,
            &v_zreset,
        ],
    )?;

    // 7. 主题 (Themes)
    let t_sys = CheckMenuItem::with_id(app, "theme.mode.system", "外观：跟随系统", true, true, None::<&str>)?;
    let t_light = CheckMenuItem::with_id(app, "theme.mode.light", "外观：浅色模式", true, false, None::<&str>)?;
    let t_dark = CheckMenuItem::with_id(app, "theme.mode.dark", "外观：深色模式", true, false, None::<&str>)?;
    let t_github = CheckMenuItem::with_id(app, "theme.preset.github", "GitHub（现代清爽）", true, true, None::<&str>)?;
    let t_news = CheckMenuItem::with_id(app, "theme.preset.newsprint", "Newsprint（书卷暖纸）", true, false, None::<&str>)?;
    let t_night = CheckMenuItem::with_id(app, "theme.preset.night", "Night（One Dark 纯暗夜）", true, false, None::<&str>)?;
    let t_pixyll = CheckMenuItem::with_id(app, "theme.preset.pixyll", "Pixyll（极简明亮）", true, false, None::<&str>)?;
    let t_nord = CheckMenuItem::with_id(app, "theme.preset.nord", "Nord（北欧冰川）", true, false, None::<&str>)?;
    let t_solar = CheckMenuItem::with_id(app, "theme.preset.solarized", "Solarized（经典护眼）", true, false, None::<&str>)?;

    app.manage(NativeMenuHandles {
        theme_mode_system: t_sys.clone(),
        theme_mode_light: t_light.clone(),
        theme_mode_dark: t_dark.clone(),
        preset_github: t_github.clone(),
        preset_newsprint: t_news.clone(),
        preset_night: t_night.clone(),
        preset_pixyll: t_pixyll.clone(),
        preset_nord: t_nord.clone(),
        preset_solarized: t_solar.clone(),
        view_source: v_source.clone(),
        view_focus: v_focus.clone(),
        view_typewriter: v_typewriter.clone(),
        view_sidebar: v_sidebar.clone(),
        view_inspector: v_inspector.clone(),
        width_standard: v_w_std.clone(),
        width_wide: v_w_wide.clone(),
        width_full: v_w_full.clone(),
    });

    let theme_submenu = Submenu::with_items(
        app,
        "主题",
        true,
        &[
            &t_sys,
            &t_light,
            &t_dark,
            &sep()?,
            &t_github,
            &t_news,
            &t_night,
            &t_pixyll,
            &t_nord,
            &t_solar,
        ],
    )?;

    // 8. 帮助 (Help)
    let h_shortcuts = MenuItem::with_id(app, "help.shortcuts", "Markdown 语法与快捷键速查", true, None::<&str>)?;
    let h_welcome = MenuItem::with_id(app, "help.welcome", "查看欢迎指南", true, None::<&str>)?;

    let help_submenu = Submenu::with_items(app, "帮助", true, &[&h_shortcuts, &h_welcome])?;

    #[cfg(target_os = "macos")]
    let menu = Menu::with_items(
        app,
        &[
            &app_submenu,
            &file_submenu,
            &edit_submenu,
            &paragraph_submenu,
            &format_submenu,
            &view_submenu,
            &theme_submenu,
            &help_submenu,
        ],
    )?;

    #[cfg(not(target_os = "macos"))]
    let menu = Menu::with_items(
        app,
        &[
            &file_submenu,
            &edit_submenu,
            &paragraph_submenu,
            &format_submenu,
            &view_submenu,
            &theme_submenu,
            &help_submenu,
        ],
    )?;

    app.set_menu(menu)?;

    app.on_menu_event(|app_handle, event| {
        let id = event.id().as_ref();
        if id == "app.quit" {
            crate::request_graceful_quit(app_handle);
            return;
        }
        if id == "file.quick_capture_hud" {
            let _ = crate::quick_capture::toggle_quick_capture_window(app_handle);
            return;
        }
        // Only forward namespaced app-menu commands (ignoring system tray menu IDs)
        if id.contains('.') {
            focus_main_window(app_handle);
            let _ = app_handle.emit("native-menu-command", id);
        }
    });

    Ok(())
}
