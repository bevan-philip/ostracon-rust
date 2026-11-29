//! The task list's motion: a row that changes place glides there from where it was, and a row that leaves
//! closes up while the rows below rise into its place.
//!
//! Each row is wrapped in a [`Slide`], which remembers where it was laid out last frame, relative to the
//! [`MotionScope`] around the list. When that changes, the row is drawn offset back at its old place and
//! eases to the new one. Whatever moved it (a keyboard move, a drop, a completion above it, a change from the
//! CLI), the row follows the same way.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use ostracon_core::TaskId;

use crate::state::View;

/// How long a completed row shows its tick before closing up.
pub const HOLD: Duration = Duration::from_millis(150);
/// How long a row takes to glide to its new place, or a departed row to close up.
pub const GLIDE: Duration = Duration::from_millis(200);

/// Fast at first, settling gently.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

/// How far through `duration` the animation that starts at `start` is at `now`, eased; 0 before it starts.
pub fn progress(start: Instant, duration: Duration, now: Instant) -> f32 {
    let elapsed = now.saturating_duration_since(start);
    ease(elapsed.as_secs_f32() / duration.as_secs_f32())
}

/// The list's motion, shared by the workspace, which marks holds and switches views, and the elements that
/// draw the rows.
#[derive(Clone, Default)]
pub struct Motion(Rc<RefCell<Tracks>>);

#[derive(Default)]
struct Tracks {
    /// Counts the scope's frames, so a row can tell whether it was drawn in the one before.
    frame: u64,
    origin: Point<Pixels>,
    width: Option<Pixels>,
    /// The list was resized this frame, so rows reflow rather than move, and jump.
    resized: bool,
    /// Glides that start before this wait for it, while a departed row shows it was completed.
    hold_until: Option<Instant>,
    view: Option<View>,
    rows: HashMap<ElementId, Track>,
}

/// Where a row was laid out, relative to the scope, and its glide there.
#[derive(Clone, Copy)]
struct Track {
    bounds: Bounds<Pixels>,
    frame: u64,
    glide: Option<Glide>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Glide {
    from: Point<Pixels>,
    start: Instant,
}

impl Glide {
    /// How far from its place the row is drawn at `now`; `None` once it has arrived.
    fn offset(&self, now: Instant) -> Option<Point<Pixels>> {
        if now >= self.start + GLIDE {
            return None;
        }
        let left = 1. - progress(self.start, GLIDE, now);
        Some(point(self.from.x * left, self.from.y * left))
    }
}

impl Motion {
    /// Holds glides that start within `HOLD` until it is over, so the rows below a completed one wait while it
    /// shows its tick.
    pub fn hold(&self) {
        self.0.borrow_mut().hold_until = Some(Instant::now() + HOLD);
    }

    /// Forgets where rows were when the list switches to another view, whose rows have no old places.
    pub fn show(&self, view: View) {
        let mut tracks = self.0.borrow_mut();
        if tracks.view != Some(view) {
            tracks.view = Some(view);
            tracks.rows.clear();
        }
    }

    /// Where a task's row was last drawn, relative to the scope.
    pub fn bounds_of(&self, id: TaskId) -> Option<Bounds<Pixels>> {
        let tracks = self.0.borrow();
        tracks
            .rows
            .get(&task_key(id))
            .filter(|t| t.frame == tracks.frame)
            .map(|t| t.bounds)
    }

    pub fn scope(&self, child: impl IntoElement) -> MotionScope {
        MotionScope {
            motion: self.clone(),
            child: child.into_any_element(),
        }
    }

    /// Wraps a row of the list, `key` telling it from the others across frames.
    pub fn slide(&self, key: impl Into<ElementId>, child: impl IntoElement) -> Slide {
        Slide {
            motion: self.clone(),
            key: key.into(),
            child: child.into_any_element(),
        }
    }
}

/// The key of a task's row.
pub fn task_key(id: TaskId) -> ElementId {
    ("task", id.0 as usize).into()
}

impl Tracks {
    /// Notes where row `key` is laid out this frame, and returns how far from there to draw it.
    fn place(
        &mut self,
        key: &ElementId,
        bounds: Bounds<Pixels>,
        now: Instant,
        still: bool,
    ) -> Point<Pixels> {
        let at = bounds.origin - self.origin;
        let bounds = Bounds::new(at, bounds.size);
        let frame = self.frame;
        let hold = self.hold_until.filter(|&h| h > now);
        let previous = self.rows.get(key).copied().filter(|t| t.frame + 1 == frame);
        let glide = match previous {
            // Moved: start from where it was drawn, which mid-glide is short of where it was laid out.
            Some(track) if track.bounds.origin != at && !self.resized && !still => {
                let drawn = track.bounds.origin
                    + track.glide.and_then(|g| g.offset(now)).unwrap_or_default();
                Some(Glide {
                    from: drawn - at,
                    start: hold.unwrap_or(now),
                })
            }
            Some(track) if !still => track.glide,
            _ => None,
        };
        let offset = glide.and_then(|g| g.offset(now));
        self.rows.insert(
            key.clone(),
            Track {
                bounds,
                frame,
                glide: offset.and(glide),
            },
        );
        offset.unwrap_or_default()
    }
}

/// Wraps the list so the rows inside can tell where they are within it.
pub struct MotionScope {
    motion: Motion,
    child: AnyElement,
}

impl IntoElement for MotionScope {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for MotionScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        {
            let mut tracks = self.motion.0.borrow_mut();
            tracks.frame += 1;
            tracks.origin = bounds.origin;
            tracks.resized = tracks.width.is_some_and(|w| w != bounds.size.width);
            tracks.width = Some(bounds.size.width);
            let frame = tracks.frame;
            // Rows that weren't drawn last frame have no place to glide from.
            tracks.rows.retain(|_, t| t.frame + 1 >= frame);
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// A row that glides when its place in the list changes.
pub struct Slide {
    motion: Motion,
    key: ElementId,
    child: AnyElement,
}

impl IntoElement for Slide {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Slide {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let offset =
            self.motion
                .0
                .borrow_mut()
                .place(&self.key, bounds, Instant::now(), cx.reduce_motion());
        if !offset.is_zero() {
            window.request_animation_frame();
        }
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    // Not gpui's glob, whose `test` would shadow the standard one.
    use gpui_kit::{Bounds, IsZero as _, Pixels, point, px, size};
    use ostracon_core::TaskId;

    use super::{GLIDE, HOLD, Tracks, task_key};

    fn row(y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(y)), size(px(100.), px(40.)))
    }

    fn frame(tracks: &mut Tracks) {
        tracks.frame += 1;
    }

    #[test]
    fn a_moved_row_glides_from_its_old_place() {
        let mut tracks = Tracks::default();
        let id = &task_key(TaskId(1));
        let start = Instant::now();
        frame(&mut tracks);
        assert!(
            tracks.place(id, row(0.), start, false).is_zero(),
            "nothing to glide from at first"
        );
        frame(&mut tracks);
        let offset = tracks.place(id, row(40.), start, false);
        assert_eq!(offset, point(px(0.), px(-40.)), "drawn where it was");
        frame(&mut tracks);
        let halfway = tracks.place(id, row(40.), start + GLIDE / 2, false);
        assert!(halfway.y > px(-40.) && halfway.y < px(0.));
        frame(&mut tracks);
        assert!(
            tracks.place(id, row(40.), start + GLIDE, false).is_zero(),
            "arrived"
        );
    }

    #[test]
    fn a_row_moved_mid_glide_starts_from_where_it_is_drawn() {
        let mut tracks = Tracks::default();
        let id = &task_key(TaskId(1));
        let start = Instant::now();
        frame(&mut tracks);
        tracks.place(id, row(0.), start, false);
        frame(&mut tracks);
        tracks.place(id, row(40.), start, false);
        frame(&mut tracks);
        let drawn = row(40.).origin.y + tracks.place(id, row(40.), start + GLIDE / 2, false).y;
        frame(&mut tracks);
        let offset = tracks.place(id, row(80.), start + GLIDE / 2, false);
        assert_eq!(row(80.).origin.y + offset.y, drawn, "no jump");
    }

    #[test]
    fn rows_jump_when_not_drawn_last_frame_or_resized() {
        let mut tracks = Tracks::default();
        let id = &task_key(TaskId(1));
        let now = Instant::now();
        frame(&mut tracks);
        tracks.place(id, row(0.), now, false);
        frame(&mut tracks);
        frame(&mut tracks);
        assert!(
            tracks.place(id, row(40.), now, false).is_zero(),
            "it was hidden in between"
        );
        frame(&mut tracks);
        tracks.resized = true;
        assert!(tracks.place(id, row(80.), now, false).is_zero());
    }

    #[test]
    fn a_hold_delays_the_glide() {
        let mut tracks = Tracks::default();
        let id = &task_key(TaskId(1));
        let now = Instant::now();
        tracks.hold_until = Some(now + HOLD);
        frame(&mut tracks);
        tracks.place(id, row(40.), now, false);
        frame(&mut tracks);
        tracks.place(id, row(0.), now, false);
        frame(&mut tracks);
        let offset = tracks.place(id, row(0.), now + HOLD / 2, false);
        assert_eq!(offset.y, px(40.), "still waiting");
    }
}
