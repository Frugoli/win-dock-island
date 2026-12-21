//! Context menu model shared by every Dock surface.
//!
//! The *content* mirrors Windows 11 (Jump Lists with Recent/Tasks, "Pin to taskbar",
//! "Close all windows", the Win+X menu on Start, Shift+right-click window menu) while the
//! renderer in `dock-render` draws it with macOS menu aesthetics (vibrant rounded panel,
//! accent highlight, checkmarks, submenus with chevrons).

use crate::config::{DockConfig, DockPosition, StackDisplayStyle, StackFolderConfig, StackSortBy};
use crate::layout::Rect;
use crate::state::{DockItem, DockItemKind, RecycleBinStatus, SystemButton};

/// Windows shell commands reachable from Dock menus (Win+X menu, taskbar menu, system buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellCommand {
    StartMenu,
    Search,
    TaskView,
    NewVirtualDesktop,
    Widgets,
    InstalledApps,
    PowerOptions,
    EventViewer,
    SystemSettings,
    DeviceManager,
    NetworkConnections,
    DiskManagement,
    ComputerManagement,
    Terminal,
    TerminalAdmin,
    TaskManager,
    Settings,
    TaskbarSettings,
    FileExplorer,
    Run,
    ShowDesktop,
    Lock,
    SignOut,
    Sleep,
    Shutdown,
    Restart,
}

/// Window state change requested from the Shift+right-click window menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    Restore,
    Minimize,
    Maximize,
}

/// One entry of a Windows Jump List (recent document, frequent item or custom task).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JumpListEntry {
    pub title: String,
    /// File system path, shell parsing name or executable to launch.
    pub target: String,
    /// Command-line arguments (custom tasks such as `--inprivate`).
    pub args: String,
    pub is_folder: bool,
}

/// Named Jump List category ("Recente", "Frequente", "Mais visitados", ...).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JumpListCategory {
    pub title: String,
    pub entries: Vec<JumpListEntry>,
}

/// Jump List of an application as Windows 11 shows it on the taskbar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JumpList {
    pub categories: Vec<JumpListCategory>,
    pub tasks: Vec<JumpListEntry>,
}

impl JumpList {
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.categories.iter().all(|c| c.entries.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    /// Launch a new instance of the target app (Win11: clicking the app name in the Jump List).
    LaunchNew,
    LaunchAsAdmin,
    OpenJumpEntry(JumpListEntry),
    FocusWindow(u64),
    WindowCommand(u64, WindowCommand),
    CloseWindow(u64),
    CloseAllWindows,
    MinimizeAllWindows,
    ShowAllWindows,
    PinToDock,
    UnpinFromDock,
    OpenFileLocation,
    /// Windows "Propriedades" sheet of the app's executable or shortcut.
    OpenProperties,
    OpenStackFolder,
    SetStackDisplay(StackDisplayStyle),
    SetStackSort(StackSortBy),
    RemoveStack,
    OpenTrash,
    EmptyTrash,
    ToggleAutoHide,
    ToggleMagnification,
    SetPosition(DockPosition),
    HideSystemButton(SystemButton),
    OpenDockSettings,
    Shell(ShellCommand),
    QuitDock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    /// `None` for rows that only host a submenu.
    pub action: Option<MenuAction>,
    pub enabled: bool,
    pub checked: bool,
    /// Optional texture-atlas key of a small icon drawn before the label.
    pub icon_key: Option<String>,
    pub submenu: Vec<MenuEntry>,
    /// Windows 11: rows shown when this row itself is right-clicked (the app name row of a
    /// Jump List opens "Abrir / Executar como administrador / ... / Propriedades").
    pub secondary: Vec<MenuEntry>,
}

impl MenuItem {
    pub fn new(label: impl Into<String>, action: MenuAction) -> Self {
        Self {
            label: label.into(),
            action: Some(action),
            enabled: true,
            checked: false,
            icon_key: None,
            submenu: Vec::new(),
            secondary: Vec::new(),
        }
    }

    pub fn with_submenu(label: impl Into<String>, submenu: Vec<MenuEntry>) -> Self {
        Self {
            label: label.into(),
            action: None,
            enabled: !submenu.is_empty(),
            checked: false,
            icon_key: None,
            submenu,
            secondary: Vec::new(),
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn icon(mut self, key: impl Into<String>) -> Self {
        self.icon_key = Some(key.into());
        self
    }

    pub fn with_secondary(mut self, entries: Vec<MenuEntry>) -> Self {
        self.secondary = entries;
        self
    }

    pub fn has_submenu(&self) -> bool {
        !self.submenu.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Header(String),
    Item(MenuItem),
    Separator,
}

impl MenuEntry {
    pub fn item(label: impl Into<String>, action: MenuAction) -> Self {
        MenuEntry::Item(MenuItem::new(label, action))
    }

    pub fn is_selectable(&self) -> bool {
        matches!(self, MenuEntry::Item(item) if item.enabled)
    }

    pub fn as_item(&self) -> Option<&MenuItem> {
        match self {
            MenuEntry::Item(item) => Some(item),
            _ => None,
        }
    }
}

/// Removes leading/trailing separators, collapses consecutive ones and drops headers
/// that ended up with no items below them.
pub fn tidy_entries(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut out: Vec<MenuEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            MenuEntry::Separator => {
                if matches!(out.last(), None | Some(MenuEntry::Separator)) {
                    continue;
                }
                if matches!(out.last(), Some(MenuEntry::Header(_))) {
                    out.pop();
                    if matches!(out.last(), None | Some(MenuEntry::Separator)) {
                        continue;
                    }
                }
                out.push(MenuEntry::Separator);
            }
            other => out.push(other),
        }
    }
    while matches!(out.last(), Some(MenuEntry::Separator) | Some(MenuEntry::Header(_))) {
        out.pop();
    }
    out
}

/// Finds the next selectable row starting after `from` (or from the edge when `None`), wrapping.
pub fn next_selectable(entries: &[MenuEntry], from: Option<usize>, forward: bool) -> Option<usize> {
    let n = entries.len();
    if n == 0 {
        return None;
    }
    let mut idx = match (from, forward) {
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
        (None, true) => 0,
        (None, false) => n - 1,
    };
    for _ in 0..n {
        if entries[idx].is_selectable() {
            return Some(idx);
        }
        idx = if forward { (idx + 1) % n } else { (idx + n - 1) % n };
    }
    None
}

/// What happens when the highlighted row is activated (click or Enter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuActivation {
    None,
    OpenedSubmenu,
    Action(MenuAction),
}

/// Live state of the open context menu (one level of submenu supported, like macOS menus).
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenuState {
    pub target_item_id: Option<String>,
    /// Fallback anchor point (cursor position) when there is no icon to attach to.
    pub anchor: (f32, f32),
    /// Rect of the Dock icon the menu belongs to; the menu is placed next to it.
    pub anchor_rect: Option<Rect>,
    pub entries: Vec<MenuEntry>,
    pub highlighted: Option<usize>,
    pub open_submenu: Option<usize>,
    pub sub_highlighted: Option<usize>,
    /// Keyboard focus is inside the submenu (Right arrow) instead of the main menu.
    pub focus_in_submenu: bool,
    /// The open submenu is a row's right-click menu (`MenuItem::secondary`).
    pub secondary_open: bool,
    /// Fade-in progress `0..=1`.
    pub appear: f32,
}

impl ContextMenuState {
    pub fn new(
        target_item_id: Option<String>,
        anchor: (f32, f32),
        anchor_rect: Option<Rect>,
        entries: Vec<MenuEntry>,
    ) -> Self {
        Self {
            target_item_id,
            anchor,
            anchor_rect,
            entries: tidy_entries(entries),
            highlighted: None,
            open_submenu: None,
            sub_highlighted: None,
            focus_in_submenu: false,
            secondary_open: false,
            appear: 0.0,
        }
    }

    pub fn submenu_entries(&self) -> Option<&[MenuEntry]> {
        let idx = self.open_submenu?;
        let item = self.entries.get(idx).and_then(MenuEntry::as_item)?;
        if self.secondary_open {
            return (!item.secondary.is_empty()).then_some(item.secondary.as_slice());
        }
        item.has_submenu().then_some(item.submenu.as_slice())
    }

    /// Windows 11: right-clicking a row with secondary entries opens them beside the row.
    pub fn open_secondary(&mut self, idx: usize) -> bool {
        let has = self
            .entries
            .get(idx)
            .and_then(MenuEntry::as_item)
            .is_some_and(|it| !it.secondary.is_empty());
        if has {
            self.highlighted = Some(idx);
            self.open_submenu = Some(idx);
            self.secondary_open = true;
            self.sub_highlighted = None;
            self.focus_in_submenu = false;
        }
        has
    }

    /// Mouse hover over a main-menu row (or `None` when over a header/separator/padding).
    pub fn hover_main(&mut self, idx: Option<usize>) {
        self.focus_in_submenu = false;
        if self.secondary_open {
            if idx.is_none() || idx == self.open_submenu {
                self.highlighted = self.open_submenu;
                return;
            }
            self.secondary_open = false;
            self.open_submenu = None;
            self.sub_highlighted = None;
        }
        match idx {
            Some(i) if self.entries.get(i).is_some_and(MenuEntry::is_selectable) => {
                self.highlighted = Some(i);
                let has_sub = self.entries[i].as_item().is_some_and(MenuItem::has_submenu);
                if has_sub {
                    if self.open_submenu != Some(i) {
                        self.open_submenu = Some(i);
                        self.sub_highlighted = None;
                    }
                } else {
                    self.open_submenu = None;
                    self.sub_highlighted = None;
                }
            }
            _ => {
                // Keep an open submenu's parent highlighted (macOS behaviour).
                self.highlighted = self.open_submenu;
            }
        }
    }

    pub fn hover_sub(&mut self, idx: Option<usize>) {
        let Some(sub) = self.submenu_entries() else {
            return;
        };
        let valid = idx.filter(|&i| sub.get(i).is_some_and(MenuEntry::is_selectable));
        self.sub_highlighted = valid;
        self.highlighted = self.open_submenu;
        self.focus_in_submenu = valid.is_some();
    }

    pub fn move_highlight(&mut self, forward: bool) {
        if self.focus_in_submenu
            && let Some(sub) = self.submenu_entries()
        {
            self.sub_highlighted = next_selectable(sub, self.sub_highlighted, forward);
            return;
        }
        self.highlighted = next_selectable(&self.entries, self.highlighted, forward);
        self.open_submenu = None;
        self.secondary_open = false;
        self.sub_highlighted = None;
    }

    /// Right arrow / Enter on a submenu parent.
    pub fn open_highlighted_submenu(&mut self) -> bool {
        let Some(i) = self.highlighted else {
            return false;
        };
        if self.secondary_open && self.open_submenu == Some(i) {
            self.focus_in_submenu = true;
            self.sub_highlighted = self.submenu_entries().and_then(|s| next_selectable(s, None, true));
            return true;
        }
        let has_sub = self.entries.get(i).and_then(MenuEntry::as_item).is_some_and(MenuItem::has_submenu);
        if !has_sub {
            return false;
        }
        self.secondary_open = false;
        self.open_submenu = Some(i);
        self.focus_in_submenu = true;
        self.sub_highlighted = self.submenu_entries().and_then(|s| next_selectable(s, None, true));
        true
    }

    /// Left arrow: leaves the submenu. Returns `false` when no submenu was open.
    pub fn close_submenu(&mut self) -> bool {
        if self.open_submenu.is_none() {
            return false;
        }
        self.highlighted = self.open_submenu;
        self.open_submenu = None;
        self.secondary_open = false;
        self.sub_highlighted = None;
        self.focus_in_submenu = false;
        true
    }

    pub fn activate_highlighted(&mut self) -> MenuActivation {
        if self.focus_in_submenu
            && let Some(sub) = self.submenu_entries()
            && let Some(item) = self.sub_highlighted.and_then(|i| sub.get(i)).and_then(MenuEntry::as_item)
        {
            return match item.action.clone() {
                Some(action) if item.enabled => MenuActivation::Action(action),
                _ => MenuActivation::None,
            };
        }
        let Some(item) = self.highlighted.and_then(|i| self.entries.get(i)).and_then(MenuEntry::as_item) else {
            return MenuActivation::None;
        };
        if !item.enabled {
            return MenuActivation::None;
        }
        if item.has_submenu() {
            self.open_highlighted_submenu();
            return MenuActivation::OpenedSubmenu;
        }
        item.action.clone().map(MenuAction::into_activation).unwrap_or(MenuActivation::None)
    }

    /// Action of a main-menu row (mouse click), opening its submenu if it has one.
    pub fn activate_main(&mut self, idx: usize) -> MenuActivation {
        self.hover_main(Some(idx));
        self.focus_in_submenu = false;
        self.activate_highlighted()
    }

    pub fn activate_sub(&mut self, idx: usize) -> MenuActivation {
        self.hover_sub(Some(idx));
        self.activate_highlighted()
    }
}

impl MenuAction {
    fn into_activation(self) -> MenuActivation {
        MenuActivation::Action(self)
    }
}

/// Context needed to build an application's menu.
#[derive(Debug, Clone, Copy)]
pub struct AppMenuContext<'a> {
    pub jump_list: &'a JumpList,
    /// Window that was in the foreground before the menu opened (gets a checkmark).
    pub foreground_hwnd: Option<u64>,
}

fn is_filesystem_path(path: &str) -> bool {
    let p = path.trim();
    p.contains('\\') || p.contains('/')
}

/// Windows 11 taskbar Jump List of a pinned/running/recent application:
/// Jump List categories and Tasks, then the app name (new instance; right-click it for
/// "Abrir / Executar como administrador / Abrir local do arquivo / Propriedades"),
/// pin/unpin and "Fechar janela" / "Fechar todas as janelas".
pub fn build_app_menu(item: &DockItem, ctx: AppMenuContext<'_>) -> Vec<MenuEntry> {
    let _ = ctx.foreground_hwnd;
    let mut entries = Vec::new();
    let running = item.is_running();

    for category in &ctx.jump_list.categories {
        if category.entries.is_empty() {
            continue;
        }
        entries.push(MenuEntry::Header(category.title.clone()));
        for entry in &category.entries {
            entries.push(MenuEntry::Item(
                MenuItem::new(entry.title.clone(), MenuAction::OpenJumpEntry(entry.clone()))
                    .icon(format!("jl:{}", entry.target.to_ascii_lowercase())),
            ));
        }
        entries.push(MenuEntry::Separator);
    }
    if !ctx.jump_list.tasks.is_empty() {
        entries.push(MenuEntry::Header("Tarefas".into()));
        for task in &ctx.jump_list.tasks {
            entries.push(MenuEntry::Item(
                MenuItem::new(task.title.clone(), MenuAction::OpenJumpEntry(task.clone()))
                    .icon(format!("jl:{}", task.target.to_ascii_lowercase())),
            ));
        }
        entries.push(MenuEntry::Separator);
    }

    let pinned = item.kind == DockItemKind::PinnedApp;
    let pin_row = || {
        if pinned {
            MenuEntry::item("Desafixar do Dock", MenuAction::UnpinFromDock)
        } else {
            MenuEntry::item("Fixar no Dock", MenuAction::PinToDock)
        }
    };
    let on_disk = is_filesystem_path(&item.exec_path);
    let app_row_menu = vec![
        MenuEntry::item("Abrir", MenuAction::LaunchNew),
        MenuEntry::item("Executar como administrador", MenuAction::LaunchAsAdmin),
        MenuEntry::Item(
            MenuItem::new("Abrir local do arquivo", MenuAction::OpenFileLocation).enabled(on_disk),
        ),
        MenuEntry::Separator,
        pin_row(),
        MenuEntry::Separator,
        MenuEntry::Item(MenuItem::new("Propriedades", MenuAction::OpenProperties).enabled(on_disk)),
    ];
    entries.push(MenuEntry::Item(
        MenuItem::new(item.name.clone(), MenuAction::LaunchNew)
            .icon(item.id.clone())
            .with_secondary(app_row_menu),
    ));
    entries.push(pin_row());

    if running {
        let label = if item.windows.len() > 1 {
            "Fechar todas as janelas"
        } else {
            "Fechar janela"
        };
        entries.push(MenuEntry::item(label, MenuAction::CloseAllWindows));
    }
    entries
}

/// Windows 11 Shift+right-click menu: window commands for one window or the whole group.
pub fn build_window_menu(item: &DockItem) -> Vec<MenuEntry> {
    match item.windows.as_slice() {
        [] => Vec::new(),
        [win] => vec![
            MenuEntry::item("Restaurar", MenuAction::WindowCommand(win.hwnd, WindowCommand::Restore)),
            MenuEntry::Item(
                MenuItem::new("Minimizar", MenuAction::WindowCommand(win.hwnd, WindowCommand::Minimize))
                    .enabled(!win.is_minimized),
            ),
            MenuEntry::item("Maximizar", MenuAction::WindowCommand(win.hwnd, WindowCommand::Maximize)),
            MenuEntry::Separator,
            MenuEntry::item("Fechar janela", MenuAction::CloseWindow(win.hwnd)),
        ],
        _ => vec![
            MenuEntry::item("Restaurar todas as janelas", MenuAction::ShowAllWindows),
            MenuEntry::item("Minimizar todas as janelas", MenuAction::MinimizeAllWindows),
            MenuEntry::Separator,
            MenuEntry::item("Fechar todas as janelas", MenuAction::CloseAllWindows),
        ],
    }
}

/// Menu of the Dock background / dividers (macOS Dock options + Windows 11 taskbar menu).
pub fn build_dock_menu(config: &DockConfig) -> Vec<MenuEntry> {
    let position = |label: &str, pos: DockPosition| {
        MenuEntry::Item(MenuItem::new(label, MenuAction::SetPosition(pos)).checked(config.position == pos))
    };
    vec![
        MenuEntry::Item(MenuItem::new("Ocultar automaticamente", MenuAction::ToggleAutoHide).checked(config.auto_hide)),
        MenuEntry::Item(
            MenuItem::new("Ampliação", MenuAction::ToggleMagnification).checked(config.magnification_enabled),
        ),
        MenuEntry::Item(MenuItem::with_submenu(
            "Posição na tela",
            vec![
                position("Esquerda", DockPosition::Left),
                position("Embaixo", DockPosition::Bottom),
                position("Direita", DockPosition::Right),
            ],
        )),
        MenuEntry::Separator,
        MenuEntry::item("Mostrar a área de trabalho", MenuAction::Shell(ShellCommand::ShowDesktop)),
        MenuEntry::item("Gerenciador de Tarefas", MenuAction::Shell(ShellCommand::TaskManager)),
        MenuEntry::item("Configurações da barra de tarefas", MenuAction::Shell(ShellCommand::TaskbarSettings)),
        MenuEntry::Separator,
        MenuEntry::item("Ajustes do Dock…", MenuAction::OpenDockSettings),
        MenuEntry::item("Sair do Win Dock Island", MenuAction::QuitDock),
    ]
}

/// The Windows 11 Win+X ("power user") menu, opened by right-clicking Start.
pub fn build_start_menu() -> Vec<MenuEntry> {
    let sh = |label: &str, cmd: ShellCommand| MenuEntry::item(label, MenuAction::Shell(cmd));
    vec![
        sh("Aplicativos instalados", ShellCommand::InstalledApps),
        sh("Opções de energia", ShellCommand::PowerOptions),
        sh("Visualizador de Eventos", ShellCommand::EventViewer),
        sh("Sistema", ShellCommand::SystemSettings),
        sh("Gerenciador de Dispositivos", ShellCommand::DeviceManager),
        sh("Conexões de Rede", ShellCommand::NetworkConnections),
        sh("Gerenciamento de Disco", ShellCommand::DiskManagement),
        sh("Gerenciamento do Computador", ShellCommand::ComputerManagement),
        sh("Terminal", ShellCommand::Terminal),
        sh("Terminal (Admin)", ShellCommand::TerminalAdmin),
        MenuEntry::Separator,
        sh("Gerenciador de Tarefas", ShellCommand::TaskManager),
        sh("Configurações", ShellCommand::Settings),
        sh("Explorador de Arquivos", ShellCommand::FileExplorer),
        sh("Pesquisar", ShellCommand::Search),
        sh("Executar", ShellCommand::Run),
        MenuEntry::Separator,
        MenuEntry::Item(MenuItem::with_submenu(
            "Desligar ou sair",
            vec![
                sh("Bloquear", ShellCommand::Lock),
                sh("Sair", ShellCommand::SignOut),
                MenuEntry::Separator,
                sh("Suspender", ShellCommand::Sleep),
                sh("Desligar", ShellCommand::Shutdown),
                sh("Reiniciar", ShellCommand::Restart),
            ],
        )),
        sh("Área de Trabalho", ShellCommand::ShowDesktop),
    ]
}

/// Menu of the Task View / Search / Widgets buttons.
pub fn build_system_button_menu(button: SystemButton) -> Vec<MenuEntry> {
    match button {
        SystemButton::Start => build_start_menu(),
        SystemButton::TaskView => vec![
            MenuEntry::item("Abrir Visão de Tarefas", MenuAction::Shell(ShellCommand::TaskView)),
            MenuEntry::item("Nova área de trabalho", MenuAction::Shell(ShellCommand::NewVirtualDesktop)),
            MenuEntry::Separator,
            MenuEntry::item("Ocultar do Dock", MenuAction::HideSystemButton(button)),
        ],
        SystemButton::Search => vec![
            MenuEntry::item("Pesquisar", MenuAction::Shell(ShellCommand::Search)),
            MenuEntry::Separator,
            MenuEntry::item("Ocultar do Dock", MenuAction::HideSystemButton(button)),
        ],
        SystemButton::Widgets => vec![
            MenuEntry::item("Abrir Widgets", MenuAction::Shell(ShellCommand::Widgets)),
            MenuEntry::Separator,
            MenuEntry::item("Ocultar do Dock", MenuAction::HideSystemButton(button)),
        ],
    }
}

pub fn build_trash_menu(recycle_bin: &RecycleBinStatus) -> Vec<MenuEntry> {
    vec![
        MenuEntry::item("Abrir", MenuAction::OpenTrash),
        MenuEntry::Separator,
        MenuEntry::Item(MenuItem::new("Esvaziar Lixeira", MenuAction::EmptyTrash).enabled(!recycle_bin.is_empty())),
    ]
}

/// macOS Stack menu: sort order, display style, open in Explorer, remove.
pub fn build_stack_menu(stack: &StackFolderConfig) -> Vec<MenuEntry> {
    let sort = |label: &str, by: StackSortBy| {
        MenuEntry::Item(MenuItem::new(label, MenuAction::SetStackSort(by)).checked(stack.sort_by == by))
    };
    let style = |label: &str, st: StackDisplayStyle| {
        MenuEntry::Item(MenuItem::new(label, MenuAction::SetStackDisplay(st)).checked(stack.display_style == st))
    };
    vec![
        MenuEntry::Item(MenuItem::with_submenu(
            "Ordenar por",
            vec![
                sort("Nome", StackSortBy::Name),
                sort("Data de modificação", StackSortBy::DateModified),
                sort("Data de adição", StackSortBy::DateAdded),
                sort("Tipo", StackSortBy::Kind),
            ],
        )),
        MenuEntry::Item(MenuItem::with_submenu(
            "Exibir como",
            vec![
                style("Automático", StackDisplayStyle::Auto),
                style("Leque", StackDisplayStyle::Fan),
                style("Grade", StackDisplayStyle::Grid),
            ],
        )),
        MenuEntry::Separator,
        MenuEntry::item(format!("Abrir \"{}\"", stack.name), MenuAction::OpenStackFolder),
        MenuEntry::Separator,
        MenuEntry::item("Remover do Dock", MenuAction::RemoveStack),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::Spring;
    use crate::state::WindowInfo;

    fn app(kind: DockItemKind, windows: Vec<WindowInfo>) -> DockItem {
        DockItem {
            id: "edge".into(),
            name: "Microsoft Edge".into(),
            kind,
            exec_path: r"C:\Program Files\Edge\msedge.exe".into(),
            args: vec![],
            app_id: "msedge".into(),
            aumid: Some("MSEdge".into()),
            windows,
            bounce: None,
            scale_spring: Spring::dock_magnification(1.0),
            badge_count: None,
        }
    }

    fn win(hwnd: u64, title: &str) -> WindowInfo {
        WindowInfo {
            hwnd,
            title: title.into(),
            app_id: "msedge.exe".into(),
            aumid: None,
            exe_path: r"C:\msedge.exe".into(),
            is_minimized: false,
            is_focused: false,
            rect: Rect::new(0.0, 0.0, 800.0, 600.0),
        }
    }

    fn labels(entries: &[MenuEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                MenuEntry::Header(h) => format!("#{h}"),
                MenuEntry::Item(i) => i.label.clone(),
                MenuEntry::Separator => "---".into(),
            })
            .collect()
    }

    #[test]
    fn app_menu_follows_windows11_jump_list() {
        let jump = JumpList {
            categories: vec![JumpListCategory {
                title: "Recente".into(),
                entries: vec![JumpListEntry {
                    title: "relatorio.pdf".into(),
                    target: r"C:\Docs\relatorio.pdf".into(),
                    args: String::new(),
                    is_folder: false,
                }],
            }],
            tasks: vec![JumpListEntry {
                title: "Nova janela InPrivate".into(),
                target: r"C:\msedge.exe".into(),
                args: "--inprivate".into(),
                is_folder: false,
            }],
        };
        let item = app(DockItemKind::PinnedApp, vec![win(1, "GitHub"), win(2, "Docs")]);
        let entries = build_app_menu(&item, AppMenuContext { jump_list: &jump, foreground_hwnd: Some(2) });
        assert_eq!(
            labels(&entries),
            vec![
                "#Recente",
                "relatorio.pdf",
                "---",
                "#Tarefas",
                "Nova janela InPrivate",
                "---",
                "Microsoft Edge",
                "Desafixar do Dock",
                "Fechar todas as janelas",
            ]
        );
        // Right-clicking the app name row opens the Windows 11 secondary menu.
        let app_row = entries[6].as_item().unwrap();
        assert_eq!(
            labels(&app_row.secondary),
            vec![
                "Abrir",
                "Executar como administrador",
                "Abrir local do arquivo",
                "---",
                "Desafixar do Dock",
                "---",
                "Propriedades",
            ]
        );
        let mut menu = ContextMenuState::new(None, (0.0, 0.0), None, entries.clone());
        assert!(menu.open_secondary(6));
        assert_eq!(menu.submenu_entries().map(|e| e.len()), Some(7));
        menu.hover_main(Some(6));
        assert!(menu.secondary_open, "hovering the same row keeps it open");
        menu.hover_main(Some(7));
        assert!(menu.submenu_entries().is_none(), "moving to another row closes it");

        // Not running, not pinned: "Fixar no Dock", no close row.
        let recent = app(DockItemKind::RecentApp, vec![]);
        let empty = JumpList::default();
        let entries = tidy_entries(build_app_menu(&recent, AppMenuContext { jump_list: &empty, foreground_hwnd: None }));
        assert_eq!(labels(&entries), vec!["Microsoft Edge", "Fixar no Dock"]);
    }

    #[test]
    fn window_menu_start_menu_and_stack_menu() {
        let one = app(DockItemKind::RunningApp, vec![win(9, "Notas")]);
        let menu = build_window_menu(&one);
        assert_eq!(labels(&menu), vec!["Restaurar", "Minimizar", "Maximizar", "---", "Fechar janela"]);
        let many = app(DockItemKind::RunningApp, vec![win(1, "a"), win(2, "b")]);
        assert_eq!(build_window_menu(&many).len(), 4);

        let start = build_start_menu();
        assert!(labels(&start).contains(&"Gerenciador de Dispositivos".to_string()));
        let power = start
            .iter()
            .filter_map(MenuEntry::as_item)
            .find(|i| i.label == "Desligar ou sair")
            .unwrap();
        assert!(power.has_submenu() && power.action.is_none());

        let stack = StackFolderConfig {
            id: "downloads".into(),
            name: "Downloads".into(),
            path: "%USERPROFILE%\\Downloads".into(),
            display_style: StackDisplayStyle::Grid,
            sort_by: StackSortBy::Name,
            max_items: 24,
        };
        let sm = build_stack_menu(&stack);
        let sort_sub = &sm[0].as_item().unwrap().submenu;
        assert!(sort_sub[0].as_item().unwrap().checked);
        assert!(labels(&sm).contains(&"Abrir \"Downloads\"".to_string()));
    }

    #[test]
    fn tidy_removes_dangling_separators_and_empty_headers() {
        let raw = vec![
            MenuEntry::Separator,
            MenuEntry::Header("Recente".into()),
            MenuEntry::Separator,
            MenuEntry::item("A", MenuAction::LaunchNew),
            MenuEntry::Separator,
            MenuEntry::Separator,
            MenuEntry::item("B", MenuAction::LaunchNew),
            MenuEntry::Separator,
            MenuEntry::Header("Vazio".into()),
        ];
        assert_eq!(labels(&tidy_entries(raw)), vec!["A", "---", "B"]);
    }

    #[test]
    fn keyboard_and_hover_navigation_with_submenu() {
        let mut menu = ContextMenuState::new(None, (0.0, 0.0), None, build_dock_menu(&DockConfig::default()));
        menu.move_highlight(true);
        assert_eq!(menu.highlighted, Some(0));
        menu.move_highlight(false);
        let last = menu.highlighted.unwrap();
        assert_eq!(
            menu.entries[last].as_item().unwrap().action,
            Some(MenuAction::QuitDock)
        );

        // Hover the "Posição na tela" parent -> submenu opens, Right/Enter enters it
        let pos_idx = menu
            .entries
            .iter()
            .position(|e| e.as_item().is_some_and(|i| i.label == "Posição na tela"))
            .unwrap();
        menu.hover_main(Some(pos_idx));
        assert_eq!(menu.open_submenu, Some(pos_idx));
        assert!(menu.open_highlighted_submenu());
        assert!(menu.focus_in_submenu);
        menu.move_highlight(true);
        assert_eq!(
            menu.activate_highlighted(),
            MenuActivation::Action(MenuAction::SetPosition(DockPosition::Bottom))
        );
        assert!(menu.close_submenu());
        assert!(!menu.close_submenu());

        // Clicking a plain row returns its action; separators are skipped by navigation
        let quit_idx = menu.entries.len() - 1;
        assert_eq!(menu.activate_main(quit_idx), MenuActivation::Action(MenuAction::QuitDock));
        assert_eq!(menu.activate_main(pos_idx), MenuActivation::OpenedSubmenu);
        assert_eq!(menu.activate_sub(0), MenuActivation::Action(MenuAction::SetPosition(DockPosition::Left)));
    }
}
