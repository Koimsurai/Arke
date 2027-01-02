//! Arke (#826): a notch of a mouse wheel glides to where it scrolls to instead of jumping there,
//! drawn at the rate of the screen.

use std::{cell::RefCell, rc::Rc, time::Duration};

use scheduler::Instant;

use crate::{App, EntityId, Pixels, Point, Window, px};

/// How fast what is left to scroll runs out, per second: half of a notch is through after about
/// 25 ms and nearly all of it after 100 ms.
const RATE: f32 = 45.;

/// How much of its speed a notch starts with: at 0 it sets off gently, at 1 at its fastest. In
/// between the first frame moves visibly, and notches in a row run into each other.
const START: f32 = 0.5;

/// How far into its way a notch sets off: a frame of a 60 Hz screen. The first frame often comes
/// right after the notch, and would show it where it was: a frame later than a jump is seen.
const HEAD_START: Duration = Duration::from_micros(16_667);

/// Along one axis, in pixels.
#[derive(Clone, Copy, Debug, Default)]
struct Along {
    /// Still to scroll
    left: f32,
    /// How fast `left` changes, per second
    speed: f32,
    /// Drawn this far past where the glide is, for being drawn on whole device pixels
    ahead: f32,
}

impl Along {
    /// Scrolls `by` more, from `offset`, which goes from `-max` to 0. The other way than it goes, it
    /// turns at once.
    fn add(&mut self, by: f32, offset: f32, max: f32) {
        if self.left * by < 0. {
            *self = Self::default();
        }
        self.left += by;
        self.speed -= RATE * START * by;
        // Where it would end lies within what there is to scroll.
        let at = offset - self.ahead;
        let left = (at + self.left).clamp(-max, 0.) - at;
        if left == 0. {
            *self = Self::default();
        } else if left != self.left {
            // In step with the shorter way.
            self.speed *= left / self.left;
            self.left = left;
        }
    }

    /// How far to move from `offset` after `seconds`. `snap` puts an offset on a device pixel,
    /// `least` of which make up one.
    fn step(&mut self, seconds: f32, offset: f32, least: f32, snap: impl Fn(f32) -> f32) -> f32 {
        if self.left == 0. {
            return 0.;
        }
        let end = offset - self.ahead + self.left;
        // A spring damped just enough not to swing, solved exactly: the way is the same however
        // often it is drawn.
        let pull = self.speed + RATE * self.left;
        let fade = (-RATE * seconds).exp();
        let left = (self.left + pull * seconds) * fade;
        self.speed = pull * fade - RATE * left;
        self.left = left;
        if left.abs() < least / 2. {
            *self = Self::default();
            return end - offset;
        }
        let drawn = snap(end - left);
        self.ahead = drawn - (end - left);
        drawn - offset
    }
}

/// What the wheel has still to scroll in a scroll area.
#[derive(Debug, Default)]
pub(crate) struct WheelGlide {
    x: Along,
    y: Along,
    /// How far the area can scroll, as last laid out
    pub(crate) max: Point<Pixels>,
    /// When it was moved last, while a frame is asked for
    moved: Option<Instant>,
}

impl WheelGlide {
    /// Whether the wheel has still something to scroll.
    pub(crate) fn is_moving(&self) -> bool {
        self.x.left != 0. || self.y.left != 0.
    }

    /// Stops where it is: something else scrolls now.
    pub(crate) fn stop(&mut self) {
        self.x = Along::default();
        self.y = Along::default();
    }

    /// Scrolls the area at `offset` by `delta` more, and has `view` drawn until it is there.
    pub(crate) fn add(
        this: &Rc<RefCell<Self>>,
        offset: &Rc<RefCell<Point<Pixels>>>,
        delta: Point<Pixels>,
        view: EntityId,
        window: &Window,
        cx: &App,
    ) {
        let mut glide = this.borrow_mut();
        let (at, max) = (*offset.borrow(), glide.max);
        glide.x.add(delta.x.as_f32(), at.x.as_f32(), max.x.as_f32());
        glide.y.add(delta.y.as_f32(), at.y.as_f32(), max.y.as_f32());
        if glide.is_moving() && glide.moved.is_none() {
            let now = cx.background_executor().now();
            glide.moved = Some(now.checked_sub(HEAD_START).unwrap_or(now));
            Self::next_frame(this.clone(), offset.clone(), view, window);
        }
    }

    fn next_frame(
        this: Rc<RefCell<Self>>,
        offset: Rc<RefCell<Point<Pixels>>>,
        view: EntityId,
        window: &Window,
    ) {
        window.on_next_frame(move |window, cx| {
            let mut glide = this.borrow_mut();
            let now = cx.background_executor().now();
            let since = glide.moved.take().map_or(Duration::ZERO, |moved| {
                now.saturating_duration_since(moved)
            });
            if !glide.is_moving() {
                return;
            }
            let (seconds, least) = (since.as_secs_f32(), 1. / window.scale_factor());
            let snap = |offset: f32| window.pixel_snap(px(offset)).as_f32();
            {
                let mut offset = offset.borrow_mut();
                let (x, y) = (offset.x.as_f32(), offset.y.as_f32());
                offset.x += px(glide.x.step(seconds, x, least, snap));
                offset.y += px(glide.y.step(seconds, y, least, snap));
            }
            cx.notify(view);
            if glide.is_moving() {
                glide.moved = Some(now);
                drop(glide);
                Self::next_frame(this, offset, view, window);
            }
        });
    }
}
