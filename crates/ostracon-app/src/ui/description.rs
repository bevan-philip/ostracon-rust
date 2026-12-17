//! Task descriptions: how tall they are in an editor, and their one-line previews under a row's name.

use std::collections::HashMap;
use std::mem;

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ostracon_core::TaskId;

use super::theme::{META_TEXT, Palette};

/// A description's line height and its padding above and below, outside the editor as inside, so
/// it doesn't shift when editing starts.
pub const DESCRIPTION_LINE: f32 = 20.;
pub const DESCRIPTION_PAD_Y: f32 = 2.;
/// The most rows a description editor grows to before it scrolls.
pub const DESCRIPTION_MAX_ROWS: usize = 12;

/// The rows' description views, kept from one frame to the next so each can tell its row whether it cut the
/// text short. A frame keeps only the views it drew.
#[derive(Default)]
pub struct DescriptionViews {
    previous: HashMap<TaskId, Entity<TextViewState>>,
    current: HashMap<TaskId, Entity<TextViewState>>,
}

impl DescriptionViews {
    pub fn start_frame(&mut self) {
        self.previous = mem::take(&mut self.current);
    }

    /// A row's description below its name: the first line, with an ellipsis when more lines follow, rendered as
    /// Markdown and cut to one row, which ends in an ellipsis when it is too long for it. The view says whether
    /// it cut the last frame short; the ellipsis is `{ellipsis}-{id}` to tests. It isn't selectable, so a click
    /// or drag on it reaches the row; a link still opens.
    pub fn preview(
        &mut self,
        id: TaskId,
        description: &str,
        ellipsis: &'static str,
        palette: &Palette,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let mut lines = description.lines();
        let first = lines.next().filter(|d| !d.is_empty())?;
        let text = if lines.any(|l| !l.trim().is_empty()) {
            format!("{first} …")
        } else {
            first.to_owned()
        };
        let view = self.view(id, &text, cx);
        let clamped = view.read(cx).is_clamped();
        Some(
            div()
                .flex()
                .text_size(px(META_TEXT))
                .text_color(palette.muted)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(TextView::new(&view).selectable(false).max_lines(1)),
                )
                .when(clamped, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .debug_selector(move || format!("{ellipsis}-{}", id.0))
                            .child("…"),
                    )
                })
                .into_any_element(),
        )
    }

    fn view(&mut self, id: TaskId, text: &str, cx: &mut App) -> Entity<TextViewState> {
        let view = match self.previous.remove(&id) {
            Some(view) => {
                view.update(cx, |v, cx| v.set_text(text, cx));
                view
            }
            None => cx.new(|cx| TextViewState::markdown(text, cx)),
        };
        self.current.insert(id, view.clone());
        view
    }
}
