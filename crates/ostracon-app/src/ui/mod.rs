//! The GPUI views: thin layers over [`crate::state::AppState`].

pub mod actions;
pub mod composer;
pub mod description;
pub mod list;
pub mod motion;
pub mod overlays;
pub mod pickers;
pub mod quick_add;
pub mod sidebar;
pub mod theme;
pub mod workspace;

/// Binds the keys of the app's actions and of the quick-add field.
pub fn bind_keys(cx: &mut gpui_kit::App) {
    actions::bind_keys(cx);
    quick_add::bind_keys(cx);
}
