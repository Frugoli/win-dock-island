pub mod config;
pub mod layout;
pub mod menu;
pub mod physics;
pub mod state;

pub use config::{
    ConfigError, DockConfig, MAX_WINDOW_GAP, DockPosition, MultiWindowClick, PinnedAppConfig,
    StackDisplayStyle, StackFolderConfig, StackSortBy, ThemeMode, VisualPreset,
};
pub use menu::{
    next_selectable, tidy_entries, ContextMenuState, JumpList, JumpListCategory, JumpListEntry,
    MenuAction, MenuActivation, MenuEntry, MenuItem, ShellCommand, WindowCommand,
};
pub use layout::{
    compute_dock_layout, compute_target_scales, magnification_factor, reserve_top_bar,
    top_bar_center_y, top_bar_height, ComputedItemLayout, DividerLayout, DockLayout, DockSection,
    HitTarget, LayoutItemInput, Rect, DEFAULT_WINDOW_GAP, STATUS_ITEM_HEIGHT, STATUS_ITEM_SPACING,
    TOP_BAR_ISLAND_HEIGHT,
};
pub use physics::{AutoHideController, BounceAnimation, PoofAnimation, Spring};
pub use state::{
    normalize_app_key, normalize_exe_filename, pinned_matches_window, DockItem, DockItemKind,
    DockState, DragSession, RecycleBinStatus, StackEntry, StackPopupState, SystemButton,
    WindowInfo,
};
