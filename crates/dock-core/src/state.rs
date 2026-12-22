use crate::config::{DockConfig, PinnedAppConfig, StackDisplayStyle, StackFolderConfig};
use crate::layout::{
    compute_dock_layout, compute_target_scales, DockLayout, DockSection, LayoutItemInput, Rect,
};
use crate::menu::{
    build_app_menu, build_dock_menu, build_stack_menu, build_system_button_menu, build_trash_menu,
    build_window_menu, AppMenuContext, ContextMenuState, JumpList, MenuEntry,
};
use crate::physics::{AutoHideController, BounceAnimation, PoofAnimation, Spring};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub hwnd: u64,
    pub title: String,
    pub app_id: String,
    pub aumid: Option<String>,
    pub exe_path: String,
    pub is_minimized: bool,
    pub is_focused: bool,
    pub rect: Rect,
}

/// Windows 11 taskbar buttons that can live at the start of the Dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemButton {
    Start,
    Search,
    TaskView,
    Widgets,
}

impl SystemButton {
    pub const ALL: [SystemButton; 4] = [
        SystemButton::Start,
        SystemButton::Search,
        SystemButton::TaskView,
        SystemButton::Widgets,
    ];

    pub fn item_id(self) -> &'static str {
        match self {
            SystemButton::Start => "system:start",
            SystemButton::Search => "system:search",
            SystemButton::TaskView => "system:taskview",
            SystemButton::Widgets => "system:widgets",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SystemButton::Start => "Iniciar",
            SystemButton::Search => "Pesquisar",
            SystemButton::TaskView => "Visão de Tarefas",
            SystemButton::Widgets => "Widgets",
        }
    }

    pub fn is_enabled(self, config: &DockConfig) -> bool {
        match self {
            SystemButton::Start => config.show_start_button,
            SystemButton::Search => config.show_search_button,
            SystemButton::TaskView => config.show_task_view_button,
            SystemButton::Widgets => config.show_widgets_button,
        }
    }

    pub fn from_item_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.item_id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockItemKind {
    /// Start / Search / Task View / Widgets (Windows 11 taskbar buttons).
    System(SystemButton),
    PinnedApp,
    RunningApp,
    RecentApp,
    StackFolder,
    Trash,
}

impl DockItemKind {
    pub fn section(self) -> DockSection {
        match self {
            // System buttons share the first group with pinned apps (no divider), like Win11.
            DockItemKind::System(_) | DockItemKind::PinnedApp => DockSection::Pinned,
            DockItemKind::RunningApp | DockItemKind::RecentApp => DockSection::RunningOrRecent,
            DockItemKind::StackFolder | DockItemKind::Trash => DockSection::FoldersAndTrash,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DockItem {
    pub id: String,
    pub name: String,
    pub kind: DockItemKind,
    pub exec_path: String,
    pub args: Vec<String>,
    pub app_id: String,
    /// Original-case AppUserModelID when known (pinned config or the running window).
    pub aumid: Option<String>,
    pub windows: Vec<WindowInfo>,
    pub bounce: Option<BounceAnimation>,
    pub scale_spring: Spring,
    pub badge_count: Option<u32>,
}

impl DockItem {
    pub fn is_running(&self) -> bool {
        !self.windows.is_empty()
    }

    pub fn bounce_offset(&self) -> f32 {
        self.bounce.map(|b| b.offset()).unwrap_or(0.0)
    }

    pub fn is_app(&self) -> bool {
        matches!(
            self.kind,
            DockItemKind::PinnedApp | DockItemKind::RunningApp | DockItemKind::RecentApp
        )
    }

    pub fn is_packaged_app(&self) -> bool {
        self.aumid.as_deref().is_some_and(|a| a.contains('!'))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecycleBinStatus {
    pub item_count: u64,
    pub size_bytes: u64,
}

impl RecycleBinStatus {
    pub fn is_empty(&self) -> bool {
        self.item_count == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackEntry {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub modified_epoch_secs: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StackPopupState {
    pub folder_id: String,
    pub folder_name: String,
    pub folder_path: String,
    pub style: StackDisplayStyle,
    pub entries: Vec<StackEntry>,
    pub anchor: (f32, f32),
    pub open_spring: Spring,
}

impl StackPopupState {
    pub fn resolved_style(&self) -> StackDisplayStyle {
        match self.style {
            StackDisplayStyle::Auto => {
                if self.entries.len() <= 9 {
                    StackDisplayStyle::Fan
                } else {
                    StackDisplayStyle::Grid
                }
            }
            explicit => explicit,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DragSession {
    pub item_id: String,
    pub origin_index: usize,
    pub current_index: usize,
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub detached_for_removal: bool,
}

/// Normalizes an executable path or AppUserModelID for consistent window-to-dock-item matching.
pub fn normalize_app_key(app_id: Option<&str>, exec_path: &str) -> String {
    if let Some(id) = app_id
        && !id.trim().is_empty()
    {
        return id.trim().to_ascii_lowercase();
    }
    let trimmed = exec_path.trim();
    let filename = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed);
    filename.to_ascii_lowercase()
}

/// Lower-case executable filename with Windows execution aliases mapped to the real binary
/// (`wt.exe` -> `windowsterminal.exe`).
pub fn normalize_exe_filename(path_or_name: &str) -> String {
    let trimmed = path_or_name.trim().trim_matches('"');
    let filename = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();
    match filename.as_str() {
        "wt.exe" => "windowsterminal.exe".to_string(),
        _ => filename,
    }
}

fn normalize_aumid(aumid: Option<&str>) -> Option<String> {
    aumid
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

fn window_group_key(w: &WindowInfo) -> String {
    if let Some(aumid) = normalize_aumid(w.aumid.as_deref()) {
        return aumid;
    }
    normalize_app_key(Some(&w.app_id), &w.exe_path)
}

/// Returns `true` when a pinned Dock item corresponds to the given open window,
/// matching either by normalized AppUserModelID (`aumid`) or by executable filename
/// (including resolved `.lnk` targets and Windows execution aliases like `wt.exe`).
pub fn pinned_matches_window(pinned: &PinnedAppConfig, resolved_exe: &str, w: &WindowInfo) -> bool {
    let pin_aumid = normalize_aumid(pinned.app_user_model_id.as_deref());
    let win_aumid = normalize_aumid(w.aumid.as_deref());

    if let (Some(pa), Some(wa)) = (pin_aumid.as_deref(), win_aumid.as_deref())
        && pa == wa
    {
        return true;
    }

    // Compatibility with mocks/callers that pass an AUMID directly in `window.app_id`.
    if let Some(pa) = pin_aumid.as_deref()
        && !w.app_id.trim().is_empty()
        && w.app_id.trim().eq_ignore_ascii_case(pa)
    {
        return true;
    }

    let pin_exe = if !resolved_exe.trim().is_empty() {
        normalize_exe_filename(resolved_exe)
    } else {
        normalize_exe_filename(&pinned.exec_path)
    };

    if !pin_exe.is_empty() {
        let win_app_exe = normalize_exe_filename(&w.app_id);
        let win_path_exe = normalize_exe_filename(&w.exe_path);
        if pin_exe == win_app_exe || (!win_path_exe.is_empty() && pin_exe == win_path_exe) {
            return true;
        }
    }

    false
}

/// Complete single-source-of-truth runtime state of the Dock.
#[derive(Debug, Clone)]
pub struct DockState {
    pub config: DockConfig,
    pub items: Vec<DockItem>,
    pub recent_apps: Vec<PinnedAppConfig>,
    pub recycle_bin: RecycleBinStatus,
    pub auto_hide: AutoHideController,
    pub cursor_pos: Option<(f32, f32)>,
    pub hovered_index: Option<usize>,
    pub preview_item_id: Option<String>,
    pub preview_hold_rect: Option<Rect>,
    pub preview_hide_timer: f32,
    pub drag: Option<DragSession>,
    pub active_stack: Option<StackPopupState>,
    pub context_menu: Option<ContextMenuState>,
    /// A status icon popover is open (it lives in `dock-app`). It may cover Dock icons, so they
    /// neither react to the cursor nor open their window previews meanwhile.
    pub status_popover_open: bool,
    pub poofs: Vec<PoofAnimation>,
    pub system_is_dark: bool,
    pub screen_width: f32,
    pub screen_height: f32,
    /// Cached resolved executable targets for pinned `.lnk` shortcuts, keyed by `pinned.id`.
    pub resolved_pin_exes: HashMap<String, String>,
}

impl DockState {
    pub fn new(config: DockConfig, screen_width: f32, screen_height: f32) -> Self {
        let config = config.sanitized();
        let auto_hide = AutoHideController::new(config.auto_hide);
        let mut state = Self {
            config,
            items: Vec::new(),
            recent_apps: Vec::new(),
            recycle_bin: RecycleBinStatus {
                item_count: 0,
                size_bytes: 0,
            },
            auto_hide,
            cursor_pos: None,
            hovered_index: None,
            preview_item_id: None,
            preview_hold_rect: None,
            preview_hide_timer: 0.0,
            drag: None,
            active_stack: None,
            context_menu: None,
            status_popover_open: false,
            poofs: Vec::new(),
            system_is_dark: true,
            screen_width,
            screen_height,
            resolved_pin_exes: HashMap::new(),
        };
        state.rebuild_items(&[]);
        state
    }

    pub fn apply_config(&mut self, config: DockConfig) {
        let current_windows: Vec<WindowInfo> = self
            .items
            .iter()
            .flat_map(|item| item.windows.clone())
            .collect();
        self.config = config.sanitized();
        self.rebuild_items(&current_windows);
    }

    /// Synchronizes currently open Windows 11 windows into the Dock, grouping by AppUserModelID/exe
    /// and promoting closed unpinned apps into the macOS "Recents" section.
    pub fn sync_windows(&mut self, windows: &[WindowInfo]) {
        // Detect unpinned running apps that just closed -> move into recents.
        let mut active_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
        for w in windows {
            active_keys.insert(window_group_key(w));
            active_keys.insert(normalize_app_key(Some(&w.app_id), &w.exe_path));
        }

        let newly_closed: Vec<PinnedAppConfig> = self
            .items
            .iter()
            .filter(|item| item.kind == DockItemKind::RunningApp && !active_keys.contains(&item.app_id))
            .map(|item| PinnedAppConfig {
                id: item.id.clone(),
                name: item.name.clone(),
                exec_path: item.exec_path.clone(),
                args: item.args.clone(),
                icon_override: None,
                app_user_model_id: Some(item.app_id.clone()),
            })
            .collect();
        for app in newly_closed {
            self.push_recent(app);
        }

        self.rebuild_items(windows);
    }

    fn push_recent(&mut self, app: PinnedAppConfig) {
        let key = normalize_app_key(app.app_user_model_id.as_deref(), &app.exec_path);
        self.recent_apps
            .retain(|r| normalize_app_key(r.app_user_model_id.as_deref(), &r.exec_path) != key);
        self.recent_apps.insert(0, app);
        self.recent_apps.truncate(self.config.max_recent_apps);
    }

    fn rebuild_items(&mut self, windows: &[WindowInfo]) {
        // Preserve live springs & bounce animations across syncs.
        let prev_map: HashMap<String, (Spring, Option<BounceAnimation>, Option<u32>)> = self
            .items
            .iter()
            .map(|it| (it.id.clone(), (it.scale_spring, it.bounce, it.badge_count)))
            .collect();

        let mut claimed = vec![false; windows.len()];
        let mut next_items = Vec::new();
        let mut claimed_keys = std::collections::HashSet::new();

        // 0. Windows 11 taskbar buttons (Start, Search, Task View, Widgets).
        for button in SystemButton::ALL {
            if !button.is_enabled(&self.config) {
                continue;
            }
            let id = button.item_id().to_string();
            let (scale_spring, bounce, badge_count) = prev_map
                .get(&id)
                .copied()
                .unwrap_or_else(|| (Spring::dock_magnification(1.0), None, None));
            next_items.push(DockItem {
                id: id.clone(),
                name: button.label().to_string(),
                kind: DockItemKind::System(button),
                exec_path: String::new(),
                args: Vec::new(),
                app_id: id,
                aumid: None,
                windows: Vec::new(),
                bounce,
                scale_spring,
                badge_count,
            });
        }

        // 1. Pinned Apps section — match by AUMID or resolved/exe filename, claiming each window once.
        for pinned in &self.config.pinned_apps {
            let key = normalize_app_key(pinned.app_user_model_id.as_deref(), &pinned.exec_path);
            let resolved_exe = self
                .resolved_pin_exes
                .get(&pinned.id)
                .map(String::as_str)
                .unwrap_or("");
            claimed_keys.insert(key.clone());
            let pin_exe = if !resolved_exe.is_empty() {
                normalize_exe_filename(resolved_exe)
            } else {
                normalize_exe_filename(&pinned.exec_path)
            };
            if !pin_exe.is_empty() {
                claimed_keys.insert(pin_exe);
            }

            let mut matched_windows = Vec::new();
            for (idx, w) in windows.iter().enumerate() {
                if claimed[idx] {
                    continue;
                }
                if pinned_matches_window(pinned, resolved_exe, w) {
                    claimed[idx] = true;
                    claimed_keys.insert(window_group_key(w));
                    claimed_keys.insert(normalize_app_key(Some(&w.app_id), &w.exe_path));
                    matched_windows.push(w.clone());
                }
            }

            let (scale_spring, mut bounce, badge_count) = prev_map
                .get(&pinned.id)
                .copied()
                .unwrap_or_else(|| (Spring::dock_magnification(1.0), None, None));

            if !matched_windows.is_empty()
                && let Some(ref mut b) = bounce
                && !b.is_attention
            {
                b.stop_gracefully();
            }
            if let Some(ref mut b) = bounce
                && b.is_attention
                && (matched_windows.is_empty() || matched_windows.iter().any(|w| w.is_focused))
            {
                b.stop_gracefully();
            }

            let aumid = pinned
                .app_user_model_id
                .clone()
                .filter(|a| !a.trim().is_empty())
                .or_else(|| matched_windows.iter().find_map(|w| w.aumid.clone()));
            next_items.push(DockItem {
                id: pinned.id.clone(),
                name: pinned.name.clone(),
                kind: DockItemKind::PinnedApp,
                exec_path: pinned.exec_path.clone(),
                args: pinned.args.clone(),
                app_id: key,
                aumid,
                windows: matched_windows,
                bounce,
                scale_spring,
                badge_count,
            });
        }

        // 2. Unpinned Running Apps (group unclaimed windows; preserve stable order from previous items first)
        let mut windows_by_key: HashMap<String, Vec<WindowInfo>> = HashMap::new();
        for (idx, w) in windows.iter().enumerate() {
            if claimed[idx] {
                continue;
            }
            let key = window_group_key(w);
            windows_by_key.entry(key).or_default().push(w.clone());
        }

        let mut ordered_unpinned_keys: Vec<String> = self
            .items
            .iter()
            .filter(|it| it.kind == DockItemKind::RunningApp && windows_by_key.contains_key(&it.app_id))
            .map(|it| it.app_id.clone())
            .collect();
        for key in windows_by_key.keys() {
            if !ordered_unpinned_keys.contains(key) {
                ordered_unpinned_keys.push(key.clone());
            }
        }

        for key in ordered_unpinned_keys {
            if let Some(win_list) = windows_by_key.remove(&key) {
                claimed_keys.insert(key.clone());
                for w in &win_list {
                    claimed_keys.insert(normalize_app_key(Some(&w.app_id), &w.exe_path));
                }
                let first = &win_list[0];
                let id = format!("run:{key}");
                let display_name = derive_app_name(&first.exe_path, &first.title);
                let (scale_spring, mut bounce, badge_count) = prev_map
                    .get(&id)
                    .copied()
                    .unwrap_or_else(|| (Spring::dock_magnification(1.0), None, None));
                if let Some(ref mut b) = bounce
                    && b.is_attention
                    && win_list.iter().any(|w| w.is_focused)
                {
                    b.stop_gracefully();
                }

                let aumid = win_list.iter().find_map(|w| w.aumid.clone());
                next_items.push(DockItem {
                    id,
                    name: display_name,
                    kind: DockItemKind::RunningApp,
                    exec_path: first.exe_path.clone(),
                    args: Vec::new(),
                    app_id: key,
                    aumid,
                    windows: win_list,
                    bounce,
                    scale_spring,
                    badge_count,
                });
            }
        }

        // 3. Recent Apps (if enabled, excluding pinned & currently running)
        if self.config.show_recents {
            let mut recents_added = 0usize;
            for recent in &self.recent_apps {
                if recents_added >= self.config.max_recent_apps {
                    break;
                }
                let key = normalize_app_key(recent.app_user_model_id.as_deref(), &recent.exec_path);
                if claimed_keys.contains(&key) {
                    continue;
                }
                claimed_keys.insert(key.clone());
                let id = format!("recent:{key}");
                let (scale_spring, bounce, badge_count) = prev_map
                    .get(&id)
                    .copied()
                    .unwrap_or_else(|| (Spring::dock_magnification(1.0), None, None));

                next_items.push(DockItem {
                    id,
                    name: recent.name.clone(),
                    kind: DockItemKind::RecentApp,
                    exec_path: recent.exec_path.clone(),
                    args: recent.args.clone(),
                    app_id: key,
                    aumid: recent.app_user_model_id.clone().filter(|a| a.contains('!') || a.contains('.')),
                    windows: Vec::new(),
                    bounce,
                    scale_spring,
                    badge_count,
                });
                recents_added += 1;
            }
        }

        // 4. Folder Stacks
        for stack in &self.config.stacks {
            let id = format!("stack:{}", stack.id);
            let (scale_spring, bounce, badge_count) = prev_map
                .get(&id)
                .copied()
                .unwrap_or_else(|| (Spring::dock_magnification(1.0), None, None));
            next_items.push(DockItem {
                id,
                name: stack.name.clone(),
                kind: DockItemKind::StackFolder,
                exec_path: stack.path.clone(),
                args: Vec::new(),
                app_id: format!("stack:{}", stack.id),
                aumid: None,
                windows: Vec::new(),
                bounce,
                scale_spring,
                badge_count,
            });
        }

        // 5. Functional Recycle Bin (Trash)
        if self.config.show_trash {
            let id = "system:trash".to_string();
            let (scale_spring, bounce, badge_count) = prev_map
                .get(&id)
                .copied()
                .unwrap_or_else(|| (Spring::dock_magnification(1.0), None, None));
            next_items.push(DockItem {
                id,
                name: "Lixeira".to_string(),
                kind: DockItemKind::Trash,
                exec_path: "shell:RecycleBinFolder".to_string(),
                args: Vec::new(),
                app_id: "system:trash".to_string(),
                aumid: None,
                windows: Vec::new(),
                bounce,
                scale_spring,
                badge_count,
            });
        }

        self.items = next_items;
    }

    pub fn trigger_launch_bounce(&mut self, item_id: &str) {
        if !self.config.animate_opening {
            return;
        }
        if let Some(item) = self.items.iter_mut().find(|it| it.id == item_id) {
            item.bounce = Some(BounceAnimation::launching(self.config.icon_size, Some(3)));
        }
    }

    pub fn pin_app(&mut self, pinned: PinnedAppConfig) {
        let key = normalize_app_key(pinned.app_user_model_id.as_deref(), &pinned.exec_path);
        let already = self.config.pinned_apps.iter().any(|p| {
            normalize_app_key(p.app_user_model_id.as_deref(), &p.exec_path) == key
        });
        if !already {
            self.config.pinned_apps.push(pinned);
            let windows: Vec<WindowInfo> = self
                .items
                .iter()
                .flat_map(|it| it.windows.clone())
                .collect();
            self.rebuild_items(&windows);
        }
    }

    pub fn unpin_app(&mut self, item_id: &str, poof_pos: Option<(f32, f32)>) -> bool {
        let before = self.config.pinned_apps.len();
        self.config.pinned_apps.retain(|p| p.id != item_id);
        let removed = self.config.pinned_apps.len() < before;
        if removed {
            if let Some((x, y)) = poof_pos {
                self.poofs.push(PoofAnimation::new(x, y));
            }
            let windows: Vec<WindowInfo> = self
                .items
                .iter()
                .flat_map(|it| it.windows.clone())
                .collect();
            self.rebuild_items(&windows);
        }
        removed
    }

    pub fn add_stack_folder(&mut self, folder: StackFolderConfig) {
        if !self.config.stacks.iter().any(|s| s.path.eq_ignore_ascii_case(&folder.path)) {
            self.config.stacks.push(folder);
            let windows: Vec<WindowInfo> = self
                .items
                .iter()
                .flat_map(|it| it.windows.clone())
                .collect();
            self.rebuild_items(&windows);
        }
    }

    /// Starts dragging a pinned Dock icon for reordering or removal.
    pub fn begin_drag(&mut self, index: usize, cursor_x: f32, cursor_y: f32) -> bool {
        let Some(item) = self.items.get(index) else {
            return false;
        };
        if item.kind != DockItemKind::PinnedApp {
            return false;
        }
        self.drag = Some(DragSession {
            item_id: item.id.clone(),
            origin_index: index,
            current_index: index,
            cursor_x,
            cursor_y,
            detached_for_removal: false,
        });
        true
    }

    /// `(index of the first pinned app in `items`, number of pinned apps)`.
    fn pinned_range(&self) -> (usize, usize) {
        let start = self
            .items
            .iter()
            .position(|i| i.kind == DockItemKind::PinnedApp)
            .unwrap_or_else(|| {
                self.items
                    .iter()
                    .take_while(|i| matches!(i.kind, DockItemKind::System(_)))
                    .count()
            });
        (start, self.config.pinned_apps.len())
    }

    pub fn update_drag(&mut self, cursor_x: f32, cursor_y: f32) {
        let layout = self.compute_layout();
        let (start, count) = self.pinned_range();
        if let Some(ref mut drag) = self.drag {
            drag.cursor_x = cursor_x;
            drag.cursor_y = cursor_y;
            drag.detached_for_removal = layout.is_detached_for_removal(cursor_x, cursor_y);
            if !drag.detached_for_removal {
                let target_idx = layout.insertion_index(cursor_x, cursor_y, DockSection::Pinned);
                let max_idx = (start + count).saturating_sub(1).max(start);
                drag.current_index = target_idx.clamp(start, max_idx);
            }
        }
    }

    /// Cancels an in-progress drag without reordering or unpinning (Esc / lost mouse capture).
    pub fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// Completes drag session: either reorders pinned apps or unpins with poof animation.
    pub fn finish_drag(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if drag.detached_for_removal {
            return self.unpin_app(&drag.item_id, Some((drag.cursor_x, drag.cursor_y)));
        }
        let (start, count) = self.pinned_range();
        let origin = drag.origin_index.saturating_sub(start);
        let current = drag.current_index.saturating_sub(start);
        if origin != current && origin < count && current < count {
            let moved = self.config.pinned_apps.remove(origin);
            self.config.pinned_apps.insert(current, moved);
            let windows: Vec<WindowInfo> = self
                .items
                .iter()
                .flat_map(|it| it.windows.clone())
                .collect();
            self.rebuild_items(&windows);
            return true;
        }
        false
    }

    pub fn open_stack(&mut self, folder_id: &str, entries: Vec<StackEntry>, anchor: (f32, f32)) {
        if let Some(cfg) = self
            .config
            .stacks
            .iter()
            .find(|s| format!("stack:{}", s.id) == folder_id || s.id == folder_id)
        {
            let mut open_spring = Spring::dock_slide(0.0);
            open_spring.set_target(1.0);
            self.active_stack = Some(StackPopupState {
                folder_id: cfg.id.clone(),
                folder_name: cfg.name.clone(),
                folder_path: cfg.path.clone(),
                style: cfg.display_style,
                entries,
                anchor,
                open_spring,
            });
            self.context_menu = None;
        }
    }

    pub fn close_popups(&mut self) {
        self.active_stack = None;
        self.context_menu = None;
        self.preview_item_id = None;
        self.preview_hold_rect = None;
        self.preview_hide_timer = 0.0;
    }

    /// Builds the menu entries for the item at `item_index`, or the Dock background menu when
    /// `None`. `window_menu` selects the Windows 11 Shift+right-click window menu for apps.
    pub fn build_menu_entries(
        &self,
        item_index: Option<usize>,
        jump_list: &JumpList,
        foreground_hwnd: Option<u64>,
        window_menu: bool,
    ) -> Vec<MenuEntry> {
        let Some(item) = item_index.and_then(|i| self.items.get(i)) else {
            return build_dock_menu(&self.config);
        };
        match item.kind {
            DockItemKind::System(button) => build_system_button_menu(button),
            DockItemKind::PinnedApp | DockItemKind::RunningApp | DockItemKind::RecentApp => {
                if window_menu && item.is_running() {
                    build_window_menu(item)
                } else {
                    build_app_menu(
                        item,
                        AppMenuContext {
                            jump_list,
                            foreground_hwnd,
                        },
                    )
                }
            }
            DockItemKind::StackFolder => self
                .stack_config_for_item(&item.id)
                .map(build_stack_menu)
                .unwrap_or_default(),
            DockItemKind::Trash => build_trash_menu(&self.recycle_bin),
        }
    }

    /// Opens a menu with prebuilt entries anchored to `anchor_rect` (icon) or `anchor` (cursor).
    pub fn open_menu(
        &mut self,
        target_item_id: Option<String>,
        anchor: (f32, f32),
        anchor_rect: Option<Rect>,
        entries: Vec<MenuEntry>,
    ) {
        self.active_stack = None;
        self.preview_item_id = None;
        self.preview_hold_rect = None;
        self.preview_hide_timer = 0.0;
        let menu = ContextMenuState::new(target_item_id, anchor, anchor_rect, entries);
        self.context_menu = if menu.entries.is_empty() { None } else { Some(menu) };
    }

    /// Builds (without Jump List data) and opens the context menu for `item_index`.
    pub fn open_context_menu(&mut self, item_index: Option<usize>, anchor: (f32, f32)) {
        let layout = self.compute_layout();
        let entries = self.build_menu_entries(item_index, &JumpList::default(), None, false);
        let target = item_index.and_then(|i| self.items.get(i)).map(|it| it.id.clone());
        let rect = item_index.and_then(|i| layout.items.get(i)).map(|c| c.icon_rect);
        self.open_menu(target, anchor, rect, entries);
    }

    pub fn stack_config_for_item(&self, item_id: &str) -> Option<&StackFolderConfig> {
        self.config
            .stacks
            .iter()
            .find(|s| format!("stack:{}", s.id) == item_id || s.id == item_id)
    }

    /// Updates a Stack's settings (sort/display) in place. Returns `true` if it exists.
    pub fn update_stack(&mut self, item_id: &str, f: impl FnOnce(&mut StackFolderConfig)) -> bool {
        match self
            .config
            .stacks
            .iter_mut()
            .find(|s| format!("stack:{}", s.id) == item_id || s.id == item_id)
        {
            Some(stack) => {
                f(stack);
                true
            }
            None => false,
        }
    }

    pub fn remove_stack(&mut self, item_id: &str) -> bool {
        let before = self.config.stacks.len();
        self.config
            .stacks
            .retain(|s| format!("stack:{}", s.id) != item_id && s.id != item_id);
        let removed = self.config.stacks.len() < before;
        if removed {
            self.refresh_items();
        }
        removed
    }

    pub fn set_system_button_visible(&mut self, button: SystemButton, visible: bool) {
        match button {
            SystemButton::Start => self.config.show_start_button = visible,
            SystemButton::Search => self.config.show_search_button = visible,
            SystemButton::TaskView => self.config.show_task_view_button = visible,
            SystemButton::Widgets => self.config.show_widgets_button = visible,
        }
        self.refresh_items();
    }

    /// Rebuilds the item list keeping the currently known windows.
    pub fn refresh_items(&mut self) {
        let windows: Vec<WindowInfo> = self.items.iter().flat_map(|it| it.windows.clone()).collect();
        self.rebuild_items(&windows);
    }

    pub fn item_index_for_window(&self, hwnd: u64) -> Option<usize> {
        self.items
            .iter()
            .position(|it| it.windows.iter().any(|w| w.hwnd == hwnd))
    }

    /// macOS attention bounce for the app owning `hwnd` (Windows `FlashWindowEx`).
    pub fn request_attention(&mut self, hwnd: u64) -> bool {
        if !self.config.bounce_on_attention {
            return false;
        }
        let size = self.config.icon_size;
        let Some(item) = self
            .items
            .iter_mut()
            .find(|it| it.windows.iter().any(|w| w.hwnd == hwnd))
        else {
            return false;
        };
        if item.bounce.is_some_and(|b| b.is_attention && !b.stopping) {
            return false;
        }
        item.bounce = Some(BounceAnimation::attention(size));
        true
    }

    /// Stops the attention bounce of the app owning `hwnd` (window activated).
    pub fn clear_attention_for_window(&mut self, hwnd: u64) {
        for item in &mut self.items {
            if item.windows.iter().any(|w| w.hwnd == hwnd)
                && let Some(ref mut b) = item.bounce
                && b.is_attention
            {
                b.stop_gracefully();
            }
        }
    }

    pub fn clear_attention_for_item(&mut self, item_id: &str) {
        if let Some(item) = self.items.iter_mut().find(|it| it.id == item_id)
            && let Some(ref mut b) = item.bounce
            && b.is_attention
        {
            b.stop_gracefully();
        }
    }

    pub fn compute_layout(&self) -> DockLayout {
        let inputs: Vec<LayoutItemInput> = self
            .items
            .iter()
            .map(|item| LayoutItemInput {
                id: item.id.clone(),
                section: item.kind.section(),
                bounce_offset: item.bounce_offset(),
                is_running: item.is_running(),
                scale_override: Some(item.scale_spring.value),
            })
            .collect();

        let insertion_gap = self
            .drag
            .as_ref()
            .filter(|d| !d.detached_for_removal)
            .map(|d| d.current_index);

        compute_dock_layout(
            self.screen_width,
            self.screen_height,
            &self.config,
            &inputs,
            self.cursor_pos,
            self.auto_hide.factor(),
            insertion_gap,
        )
    }

    /// Returns `true` when `(cx, cy)` lies within the screen-edge reveal strip for the active
    /// Dock position (used both by hover tracking and global `GetCursorPos` auto-hide wakeup).
    pub fn is_cursor_at_reveal_edge(&self, cx: f32, cy: f32) -> bool {
        const EDGE_STRIP_PX: f32 = 6.0;
        match self.config.position {
            crate::config::DockPosition::Bottom => {
                cx >= -1.0
                    && cx <= self.screen_width + 1.0
                    && cy >= self.screen_height - EDGE_STRIP_PX
                    && cy <= self.screen_height + 1.0
            }
            crate::config::DockPosition::Left => {
                cy >= -1.0
                    && cy <= self.screen_height + 1.0
                    && cx >= -1.0
                    && cx <= EDGE_STRIP_PX
            }
            crate::config::DockPosition::Right => {
                cy >= -1.0
                    && cy <= self.screen_height + 1.0
                    && cx >= self.screen_width - EDGE_STRIP_PX
                    && cx <= self.screen_width + 1.0
            }
        }
    }

    /// Advances all physics/animations by `dt` seconds.
    /// Returns `true` if another frame must be rendered (`false` allows 0% CPU idle sleep!).
    pub fn tick(&mut self, dt: f32) -> bool {
        let mut active = false;

        let cursor_at_edge = self
            .cursor_pos
            .is_some_and(|(cx, cy)| self.is_cursor_at_reveal_edge(cx, cy));

        let preliminary_layout = self.compute_layout();
        let cursor_over_dock = self
            .cursor_pos
            .is_some_and(|(cx, cy)| preliminary_layout.is_point_interactive(cx, cy));
        let cursor_in_preview_hold = self.preview_item_id.is_some()
            && self
                .cursor_pos
                .is_some_and(|(cx, cy)| self.preview_hold_rect.is_some_and(|r| r.contains(cx, cy)));
        let keep_open = self.active_stack.is_some()
            || self.context_menu.is_some()
            || self.drag.is_some()
            || cursor_in_preview_hold;

        if self.auto_hide.update(
            dt,
            self.config.auto_hide,
            self.config.auto_hide_delay_ms,
            cursor_at_edge,
            cursor_over_dock,
            keep_open,
        ) {
            active = true;
        }

        // Update hovered item & window preview target (with hover-bridge persistence & 300ms hide grace).
        const PREVIEW_HIDE_GRACE_SECS: f32 = 0.30;
        let hit = self
            .cursor_pos
            .map(|(cx, cy)| preliminary_layout.hit_test(cx, cy));
        self.hovered_index = match hit {
            Some(crate::layout::HitTarget::Item(idx)) if !self.status_popover_open => Some(idx),
            _ => None,
        };
        if !self.config.show_window_previews
            || self.status_popover_open
            || self.context_menu.is_some()
            || self.active_stack.is_some()
            || self.drag.is_some()
        {
            self.preview_item_id = None;
            self.preview_hold_rect = None;
            self.preview_hide_timer = 0.0;
        } else {
            if let Some(ref current_id) = self.preview_item_id {
                let still_running = self
                    .items
                    .iter()
                    .any(|it| &it.id == current_id && it.is_running());
                if !still_running {
                    self.preview_item_id = None;
                    self.preview_hold_rect = None;
                    self.preview_hide_timer = 0.0;
                }
            }

            let hovered = self
                .hovered_index
                .and_then(|i| self.items.get(i))
                .map(|it| (it.id.clone(), it.is_running()));

            if let Some((new_id, true)) = hovered {
                if self.preview_item_id.as_deref() != Some(new_id.as_str()) {
                    self.preview_hold_rect = None;
                }
                self.preview_item_id = Some(new_id);
                self.preview_hide_timer = 0.0;
            } else if hovered.is_some() {
                // The cursor is on another icon (pinned app, Start, Trash...): its tooltip
                // replaces the preview at once, even inside a wide preview's hover bridge.
                self.preview_item_id = None;
                self.preview_hold_rect = None;
                self.preview_hide_timer = 0.0;
            } else if self.preview_item_id.is_some() {
                if cursor_in_preview_hold {
                    self.preview_hide_timer = 0.0;
                } else {
                    self.preview_hide_timer += dt.max(0.0);
                    if self.preview_hide_timer >= PREVIEW_HIDE_GRACE_SECS {
                        self.preview_item_id = None;
                        self.preview_hold_rect = None;
                        self.preview_hide_timer = 0.0;
                    } else {
                        active = true;
                    }
                }
            }
        }

        // Compute magnification target scales & advance per-item springs.
        let base_pitch = self.config.icon_size + (self.config.icon_size * 0.16).clamp(6.0, 14.0);
        let first_center = preliminary_layout
            .items
            .first()
            .map(|it| match self.config.position {
                crate::config::DockPosition::Bottom => it.icon_rect.center_x(),
                crate::config::DockPosition::Left | crate::config::DockPosition::Right => {
                    it.icon_rect.center_y()
                }
            })
            .unwrap_or(self.screen_width * 0.5);

        let cursor_main = if cursor_over_dock {
            self.cursor_pos.map(|(cx, cy)| match self.config.position {
                crate::config::DockPosition::Bottom => cx,
                crate::config::DockPosition::Left | crate::config::DockPosition::Right => cy,
            })
        } else {
            None
        };

        let target_scales = compute_target_scales(
            self.items.len(),
            base_pitch,
            first_center,
            cursor_main,
            &self.config,
        );

        // macOS keeps the Dock magnification frozen while one of its menus is open.
        let freeze_magnification = self.context_menu.is_some() || self.status_popover_open;
        for (item, target_scale) in self.items.iter_mut().zip(target_scales) {
            if !freeze_magnification {
                item.scale_spring.set_target(target_scale);
            }
            if item.scale_spring.step(dt) {
                active = true;
            }
            if let Some(ref mut bounce) = item.bounce {
                if bounce.step(dt) {
                    active = true;
                } else {
                    item.bounce = None;
                }
            }
        }

        // Context menu fade-in.
        if let Some(ref mut menu) = self.context_menu
            && menu.appear < 1.0
        {
            menu.appear = (menu.appear + dt.max(0.0) / 0.12).min(1.0);
            active = true;
        }

        // Step active Stack popup spring.
        if let Some(ref mut stack) = self.active_stack
            && stack.open_spring.step(dt)
        {
            active = true;
        }

        // Step poof animations.
        self.poofs.retain_mut(|poof| {
            let keep = poof.step(dt);
            if keep {
                active = true;
            }
            keep
        });

        active
    }
}

fn derive_app_name(exe_path: &str, fallback_title: &str) -> String {
    let filename = exe_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim();
    let stem = filename
        .strip_suffix(".exe")
        .or_else(|| filename.strip_suffix(".EXE"))
        .unwrap_or(filename);
    if stem.is_empty() {
        return fallback_title.to_string();
    }
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => fallback_title.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::MenuAction;

    fn sample_window(hwnd: u64, app_id: &str, exe: &str, title: &str) -> WindowInfo {
        WindowInfo {
            hwnd,
            title: title.into(),
            app_id: app_id.into(),
            aumid: None,
            exe_path: exe.into(),
            is_minimized: false,
            is_focused: false,
            rect: Rect::new(100.0, 100.0, 1000.0, 700.0),
        }
    }

    #[test]
    fn normalize_app_key_prefers_aumid_and_falls_back_to_filename() {
        assert_eq!(
            normalize_app_key(Some("  MSEdge  "), r"C:\foo\msedge.exe"),
            "msedge"
        );
        assert_eq!(
            normalize_app_key(Some("   "), r"C:\Windows\System32\Code.EXE"),
            "code.exe"
        );
        assert_eq!(normalize_app_key(None, "/usr/bin/cargo"), "cargo");
    }

    #[test]
    fn sync_windows_groups_pinned_unpinned_and_promotes_recents() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        // Initially: Start + Task View + 4 pinned + 1 stack + 1 trash = 8 items
        assert_eq!(state.items.len(), 8);
        assert_eq!(state.items[0].kind, DockItemKind::System(SystemButton::Start));
        assert_eq!(state.items[1].kind, DockItemKind::System(SystemButton::TaskView));

        let w_edge = sample_window(1, "MSEdge", r"C:\msedge.exe", "GitHub");
        let w_spotify = sample_window(2, "Spotify", r"C:\Users\h\Spotify.exe", "Music");
        state.sync_windows(&[w_edge.clone(), w_spotify]);

        // Edge matched pinned item, Spotify added as RunningApp
        assert_eq!(state.items.len(), 9);
        let edge = state.items.iter().find(|i| i.id == "edge").unwrap();
        assert!(edge.is_running());
        let spotify = state.items.iter().find(|i| i.kind == DockItemKind::RunningApp).unwrap();
        assert_eq!(spotify.name, "Spotify");

        // Close Spotify -> moves into RecentApp!
        state.sync_windows(&[w_edge]);
        let recent = state.items.iter().find(|i| i.kind == DockItemKind::RecentApp).unwrap();
        assert_eq!(recent.name, "Spotify");
        assert!(!recent.is_running());
    }

    #[test]
    fn launch_bounce_and_idle_tick_convergence() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        state.trigger_launch_bounce("edge");
        assert!(state.tick(0.1));

        // Simulate enough frames for bounce to complete and dock to settle to 0% CPU idle
        let mut settled = false;
        for _ in 0..300 {
            if !state.tick(1.0 / 60.0) {
                settled = true;
                break;
            }
        }
        assert!(settled, "Dock must settle to idle (false) when no animations remain");
    }

    #[test]
    fn drag_and_drop_reorder_and_detach_poof() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let initial_first = state.config.pinned_apps[0].id.clone();
        let initial_second = state.config.pinned_apps[1].id.clone();

        // Non-pinned items (Trash, Start button) cannot be dragged
        let trash_idx = state.items.len() - 1;
        assert!(!state.begin_drag(trash_idx, 1000.0, 1040.0));
        assert!(!state.begin_drag(0, 1000.0, 1040.0));

        // Reorder first pinned item past second (pinned apps start after the system buttons)
        let p0 = state.items.iter().position(|i| i.kind == DockItemKind::PinnedApp).unwrap();
        let layout = state.compute_layout();
        assert!(state.begin_drag(p0, layout.items[p0].icon_rect.center_x(), layout.pill_rect.center_y()));
        state.update_drag(layout.items[p0 + 2].icon_rect.center_x(), layout.pill_rect.center_y());
        assert!(state.finish_drag());
        assert_eq!(state.config.pinned_apps[0].id, initial_second);
        assert!(state.config.pinned_apps.iter().any(|p| p.id == initial_first));

        // Dragging a pinned app over the Start button clamps it to the first pinned slot
        assert!(state.begin_drag(p0 + 1, layout.items[p0 + 1].icon_rect.center_x(), layout.pill_rect.center_y()));
        state.update_drag(layout.items[0].icon_rect.x + 1.0, layout.pill_rect.center_y());
        assert_eq!(state.drag.as_ref().unwrap().current_index, p0);
        assert!(state.cancel_drag());
        assert!(state.drag.is_none());

        // Drag far away from dock to unpin with poof animation
        let count_before = state.config.pinned_apps.len();
        assert!(state.begin_drag(p0, 960.0, 1040.0));
        state.update_drag(960.0, 200.0);
        assert!(state.drag.as_ref().unwrap().detached_for_removal);
        assert!(state.finish_drag());
        assert_eq!(state.config.pinned_apps.len(), count_before - 1);
        assert_eq!(state.poofs.len(), 1);
        assert!(state.tick(0.1));
        assert!(!state.tick(0.4));
        assert!(state.poofs.is_empty());
    }

    #[test]
    fn stacks_and_context_menu() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        state.recycle_bin.item_count = 3;
        state.recycle_bin.size_bytes = 4096;

        // Open downloads stack (few items -> Auto resolves to Fan)
        let entries = vec![StackEntry {
            name: "report.pdf".into(),
            full_path: r"C:\Users\h\Downloads\report.pdf".into(),
            is_dir: false,
            modified_epoch_secs: 100,
            size_bytes: 1024,
        }];
        state.open_stack("downloads", entries, (1100.0, 1000.0));
        assert_eq!(
            state.active_stack.as_ref().unwrap().resolved_style(),
            StackDisplayStyle::Fan
        );

        // Open Trash context menu (non-empty enables EmptyTrash)
        let has_action = |state: &DockState, action: MenuAction| {
            state.context_menu.as_ref().is_some_and(|m| {
                m.entries
                    .iter()
                    .filter_map(MenuEntry::as_item)
                    .any(|i| i.enabled && i.action.as_ref() == Some(&action))
            })
        };
        let trash_idx = state.items.len() - 1;
        state.open_context_menu(Some(trash_idx), (1200.0, 1000.0));
        assert!(state.active_stack.is_none());
        assert!(has_action(&state, MenuAction::EmptyTrash));
        assert!(state.context_menu.as_ref().unwrap().anchor_rect.is_some());

        // Background context menu
        state.open_context_menu(None, (960.0, 1050.0));
        assert!(has_action(&state, MenuAction::OpenDockSettings));
        assert!(state.context_menu.as_ref().unwrap().anchor_rect.is_none());

        // Start button opens the Win+X menu
        state.open_context_menu(Some(0), (20.0, 1050.0));
        assert!(has_action(&state, MenuAction::Shell(crate::menu::ShellCommand::DeviceManager)));

        // Menu fades in and freezes magnification while open
        assert!(state.tick(0.05));
        assert!(state.context_menu.as_ref().unwrap().appear > 0.0);

        state.close_popups();
        assert!(state.context_menu.is_none());
    }

    #[test]
    fn pin_app_add_stack_and_apply_config() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let initial_pins = state.config.pinned_apps.len();
        state.pin_app(PinnedAppConfig {
            id: "vscode".into(),
            name: "VS Code".into(),
            exec_path: r"C:\Code.exe".into(),
            args: vec![],
            icon_override: None,
            app_user_model_id: Some("VSCode".into()),
        });
        // Duplicate pin ignored
        state.pin_app(PinnedAppConfig {
            id: "vscode2".into(),
            name: "VS Code".into(),
            exec_path: r"C:\Code.exe".into(),
            args: vec![],
            icon_override: None,
            app_user_model_id: Some("VSCode".into()),
        });
        assert_eq!(state.config.pinned_apps.len(), initial_pins + 1);

        state.add_stack_folder(StackFolderConfig {
            id: "docs".into(),
            name: "Documents".into(),
            path: r"C:\Users\h\Documents".into(),
            display_style: StackDisplayStyle::Grid,
            sort_by: crate::config::StackSortBy::Name,
            max_items: 16,
        });
        assert_eq!(state.config.stacks.len(), 2);

        let mut new_cfg = state.config.clone();
        new_cfg.icon_size = 68.0;
        new_cfg.show_window_previews = false;
        state.apply_config(new_cfg);
        assert_eq!(state.config.icon_size, 68.0);
        assert!(!state.tick(0.016));
    }

    #[test]
    fn stack_auto_resolves_to_grid_when_many_entries() {
        let mut entries = Vec::new();
        for i in 0..12 {
            entries.push(StackEntry {
                name: format!("file_{i}.txt"),
                full_path: format!(r"C:\Downloads\file_{i}.txt"),
                is_dir: false,
                modified_epoch_secs: i as u64,
                size_bytes: 10,
            });
        }
        let popup = StackPopupState {
            folder_id: "downloads".into(),
            folder_name: "Downloads".into(),
            folder_path: r"C:\Downloads".into(),
            style: StackDisplayStyle::Auto,
            entries,
            anchor: (0.0, 0.0),
            open_spring: Spring::dock_slide(1.0),
        };
        assert_eq!(popup.resolved_style(), StackDisplayStyle::Grid);
    }

    #[test]
    fn real_win32_exe_app_ids_match_default_pinned_apps_without_duplicates() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);

        // Real Windows enumerate_windows returns lowercase exe filename in app_id ("msedge.exe", etc.)
        let w_edge = sample_window(
            101,
            "msedge.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            "GitHub - Microsoft Edge",
        );
        let w_explorer = sample_window(
            102,
            "explorer.exe",
            r"C:\Windows\explorer.exe",
            "Downloads",
        );
        let w_terminal = sample_window(
            103,
            "windowsterminal.exe",
            r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\WindowsTerminal.exe",
            "PowerShell",
        );
        let w_notepad = sample_window(
            104,
            "notepad.exe",
            r"C:\Windows\System32\notepad.exe",
            "Sem título - Bloco de Notas",
        );

        state.sync_windows(&[w_edge, w_explorer, w_terminal, w_notepad]);

        for pin_id in ["explorer", "edge", "terminal", "notepad"] {
            let item = state
                .items
                .iter()
                .find(|i| i.id == pin_id)
                .unwrap_or_else(|| panic!("missing pinned item {pin_id}"));
            assert!(
                item.is_running(),
                "pinned item '{pin_id}' should be detected as running"
            );
        }
        assert!(
            !state
                .items
                .iter()
                .any(|i| i.kind == DockItemKind::RunningApp),
            "no duplicate RunningApp items should be created: {:?}",
            state
                .items
                .iter()
                .filter(|i| i.kind == DockItemKind::RunningApp)
                .map(|i| &i.id)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn pinned_matches_by_aumid_exe_name_or_resolved_lnk_shortcut() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);

        // Edge with both exe app_id and real lowercase AUMID
        let mut w_edge = sample_window(
            201,
            "msedge.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            "Docs",
        );
        w_edge.aumid = Some("msedge".into());

        // Terminal with real AUMID
        let mut w_term = sample_window(
            202,
            "windowsterminal.exe",
            r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\WindowsTerminal.exe",
            "Windows PowerShell",
        );
        w_term.aumid = Some("microsoft.windowsterminal_8wekyb3d8bbwe!app".into());

        // Pinned .lnk shortcut resolved to Code.exe
        state.pin_app(PinnedAppConfig {
            id: "pin_vscode_lnk".into(),
            name: "Visual Studio Code".into(),
            exec_path: r"C:\Users\h\Desktop\Visual Studio Code.lnk".into(),
            args: Vec::new(),
            icon_override: None,
            app_user_model_id: None,
        });
        state.resolved_pin_exes.insert(
            "pin_vscode_lnk".into(),
            r"C:\Users\h\AppData\Local\Programs\Microsoft VS Code\Code.exe".into(),
        );
        let w_code = sample_window(
            203,
            "code.exe",
            r"C:\Users\h\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            "dock-win11 - Visual Studio Code",
        );

        state.sync_windows(&[w_edge, w_term, w_code]);

        assert!(state.items.iter().find(|i| i.id == "edge").unwrap().is_running());
        assert!(state.items.iter().find(|i| i.id == "terminal").unwrap().is_running());
        assert!(state
            .items
            .iter()
            .find(|i| i.id == "pin_vscode_lnk")
            .unwrap()
            .is_running());
        assert!(
            !state
                .items
                .iter()
                .any(|i| i.kind == DockItemKind::RunningApp),
            "no duplicate RunningApp should be created"
        );
    }

    #[test]
    fn preview_persists_when_moving_cursor_into_hold_rect_and_grace_period() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let w_edge = sample_window(
            301,
            "msedge.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            "Edge Window",
        );
        let w_note = sample_window(
            302,
            "notepad.exe",
            r"C:\Windows\System32\notepad.exe",
            "Notes",
        );
        state.sync_windows(&[w_edge, w_note]);

        let layout = state.compute_layout();
        let edge_idx = state.items.iter().position(|i| i.id == "edge").unwrap();
        let note_idx = state.items.iter().position(|i| i.id == "notepad").unwrap();
        let edge_rect = layout.items[edge_idx].icon_rect;
        let note_rect = layout.items[note_idx].icon_rect;

        // 1. Hover over Edge icon -> preview opens
        state.cursor_pos = Some((edge_rect.center_x(), edge_rect.center_y()));
        state.tick(0.016);
        assert_eq!(state.preview_item_id.as_deref(), Some("edge"));

        // 2. Move cursor above icon into the preview popup area (outside icon hit_rect)
        let hold_rect = Rect::new(
            edge_rect.center_x() - 100.0,
            edge_rect.y - 160.0,
            200.0,
            165.0,
        );
        state.preview_hold_rect = Some(hold_rect);
        state.cursor_pos = Some((hold_rect.center_x(), hold_rect.y + 40.0));
        state.tick(0.016);
        assert_eq!(
            state.preview_item_id.as_deref(),
            Some("edge"),
            "preview must stay open while cursor is inside preview_hold_rect"
        );

        // 3. Move cursor outside both icon and preview_hold_rect for 0.2s -> still open (300ms grace)
        state.cursor_pos = Some((100.0, 100.0));
        assert!(state.tick(0.20));
        assert_eq!(state.preview_item_id.as_deref(), Some("edge"));

        // 4. Another 0.15s (total 0.35s > 0.30s) -> preview closes
        state.tick(0.15);
        assert_eq!(state.preview_item_id, None);

        // 5. Re-open on Edge, leave briefly (0.1s), then hover Notepad -> switches immediately
        state.cursor_pos = Some((edge_rect.center_x(), edge_rect.center_y()));
        state.tick(0.016);
        assert_eq!(state.preview_item_id.as_deref(), Some("edge"));
        state.cursor_pos = Some((100.0, 100.0));
        state.tick(0.10);
        assert_eq!(state.preview_item_id.as_deref(), Some("edge"));
        state.cursor_pos = Some((note_rect.center_x(), note_rect.center_y()));
        state.tick(0.016);
        assert_eq!(state.preview_item_id.as_deref(), Some("notepad"));
    }

    #[test]
    fn open_status_popover_blocks_hover_previews_and_magnification() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        state.sync_windows(&[sample_window(1, "MSEdge", r"C:\msedge.exe", "GitHub")]);
        let idx = state.items.iter().position(|i| i.id == "edge").unwrap();
        let rect = state.compute_layout().items[idx].icon_rect;
        let over_edge = Some((rect.center_x(), rect.center_y()));

        // A preview that is already open closes with the popover...
        state.cursor_pos = over_edge;
        state.tick(0.016);
        assert_eq!(state.preview_item_id.as_deref(), Some("edge"));
        let mut opened = state.clone();
        opened.status_popover_open = true;
        opened.tick(0.016);
        assert_eq!(opened.preview_item_id, None, "closed at once, without the hover grace time");
        state.cursor_pos = None;
        for _ in 0..120 {
            state.tick(1.0 / 60.0);
        }
        state.status_popover_open = true;
        // ...and hovering the icon under the popover does nothing.
        state.cursor_pos = over_edge;
        for _ in 0..60 {
            state.tick(1.0 / 60.0);
        }
        assert_eq!((state.hovered_index, state.preview_item_id.clone()), (None, None));
        assert_eq!(state.compute_layout().items[idx].icon_rect, rect, "not magnified");

        // Back to normal once it closes.
        state.status_popover_open = false;
        state.tick(0.016);
        assert_eq!(state.hovered_index, Some(idx));
        assert_eq!(state.preview_item_id.as_deref(), Some("edge"));
    }

    #[test]
    fn hovering_any_other_icon_closes_preview_even_inside_hold_rect() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let w_note = sample_window(
            302,
            "notepad.exe",
            r"C:\Windows\System32\notepad.exe",
            "Notes",
        );
        state.sync_windows(&[w_note]);
        let layout = state.compute_layout();
        let note_idx = state.items.iter().position(|i| i.id == "notepad").unwrap();
        let other_idx = state
            .items
            .iter()
            .position(|i| !i.is_running() && i.id != "notepad")
            .expect("a pinned, not running item");
        let note_rect = layout.items[note_idx].icon_rect;
        let other_rect = layout.items[other_idx].icon_rect;

        state.cursor_pos = Some((note_rect.center_x(), note_rect.center_y()));
        state.tick(0.016);
        assert_eq!(state.preview_item_id.as_deref(), Some("notepad"));

        // A very wide preview (many windows) whose hold area covers the whole Dock.
        state.preview_hold_rect = Some(Rect::new(0.0, 0.0, 1920.0, 1080.0));
        state.cursor_pos = Some((other_rect.center_x(), other_rect.center_y()));
        state.tick(0.016);
        assert_eq!(state.preview_item_id, None, "another icon's tooltip replaces the preview");
    }

    #[test]
    fn attention_bounce_starts_on_flash_and_stops_when_focused() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        let w = sample_window(900, "notepad.exe", r"C:\Windows\System32\notepad.exe", "Notas");
        state.sync_windows(std::slice::from_ref(&w));
        assert!(state.request_attention(900));
        let idx = state.item_index_for_window(900).unwrap();
        assert!(state.items[idx].bounce.unwrap().is_attention);
        // Re-sync while unfocused keeps bouncing
        state.sync_windows(std::slice::from_ref(&w));
        assert!(!state.items[idx].bounce.unwrap().stopping);
        // Window gets focused -> bounce finishes gracefully
        let mut focused = w.clone();
        focused.is_focused = true;
        state.sync_windows(&[focused]);
        assert!(state.items[idx].bounce.unwrap().stopping);
        assert!(!state.request_attention(12345));

        state.config.bounce_on_attention = false;
        assert!(!state.request_attention(900));
    }

    #[test]
    fn system_buttons_follow_config_and_can_be_hidden() {
        let mut state = DockState::new(DockConfig::default(), 1920.0, 1080.0);
        assert!(state.items.iter().any(|i| i.id == "system:taskview"));
        state.set_system_button_visible(SystemButton::TaskView, false);
        assert!(!state.items.iter().any(|i| i.id == "system:taskview"));
        assert!(!state.config.show_task_view_button);
        state.set_system_button_visible(SystemButton::Search, true);
        assert_eq!(state.items[1].kind, DockItemKind::System(SystemButton::Search));
        assert_eq!(SystemButton::from_item_id("system:start"), Some(SystemButton::Start));

        // Stack helpers
        assert!(state.update_stack("stack:downloads", |s| s.sort_by = crate::config::StackSortBy::Name));
        assert_eq!(state.config.stacks[0].sort_by, crate::config::StackSortBy::Name);
        assert!(state.remove_stack("stack:downloads"));
        assert!(!state.items.iter().any(|i| i.kind == DockItemKind::StackFolder));
    }
}
