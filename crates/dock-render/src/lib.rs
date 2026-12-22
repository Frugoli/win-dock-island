pub mod atlas;
pub mod icons;
pub mod palette;
pub mod scene;
pub mod shaders;
pub mod status_popover;
pub mod symbols;

#[cfg(windows)]
pub mod gpu;

pub use atlas::{AtlasRegion, TextRegion, TextWeight, TextureAtlas};
pub use icons::{generic_file_icon, system_button_icon};
pub use palette::GlassPalette;
pub use scene::{
    build_dock_scene, build_dock_scene_full, build_dock_scene_with_thumbnails, compute_dirty_rect,
    copy_padded_bgra_subrect, file_icon_key, frame_unchanged, place_popup, BatteryIndicator,
    ContextMenuLayout, DirtyRect, DockScene, FrameSignature, GlassPillUniform, MenuHit,
    MenuRowLayout, ScreenUniform, SpriteInstance, StackCardLayout, StackPopupLayout,
    StatusBarContent, StatusBarScene, StatusItem, StatusItemKind, SubmenuLayout, WindowPreviewCard,
    WindowPreviewPopup, MENU_FONT_PX,
};
pub use shaders::{GLASS_PILL_WGSL, SPRITE_WGSL};
pub use status_popover::{
    StatusPopoverAction, StatusPopoverAudioDevice, StatusPopoverButton, StatusPopoverCalendar,
    StatusPopoverCalendarCell, StatusPopoverHit, StatusPopoverKind, StatusPopoverLayout,
    StatusPopoverModel, StatusPopoverPowerPlan, StatusPopoverWifiNetwork, StatusPopoverWifiNotice,
};
pub use symbols::StatusSymbol;
