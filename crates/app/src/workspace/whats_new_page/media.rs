//! A highlight's picture on What's new: its first frame, then its animation played three times,
//! stopping on the last frame, with one button that plays, pauses or plays it again. Nothing is
//! decoded before the card is on screen, the animation waits while it isn't (scrolled away, the
//! page's tab in the background), and the frames leave memory and the GPU when the page closes.
//! With Windows' animation effects off it stays on its first frame until the button is pressed.
//!
//! GPUI's `img` loops an animation for ever, so the frames are decoded here and drawn one at a
//! time, each for as long as the file says.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    ClickEvent, Context, Corners, ObjectFit, RenderImage, Subscription, Task, Window, canvas, div,
    prelude::*,
};
use rust_i18n::t;

use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::theme;
use crate::whats_new::Media;

/// How many times an animation plays before it stops on its last frame.
const PLAYS: u8 = 3;
/// The most frames decoded: 4 seconds at 12 frames a second is 48; more would only cost memory.
const MAX_FRAMES: usize = 60;
/// The shortest a frame shows (a WebP may say 0 ms).
const MIN_FRAME: Duration = Duration::from_millis(20);

/// Where the picture is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Play {
    /// On its first frame, not played yet.
    Still,
    /// Playing.
    Playing,
    /// Stopped by the button where it was.
    Paused,
    /// Played its times, on its last frame.
    Done,
}

/// One card's picture and its player.
#[expect(
    clippy::struct_excessive_bools,
    reason = "separate facts about the player, each set on its own"
)]
pub(crate) struct CardMedia {
    /// The card's place, for element ids.
    ix: usize,
    media: Media,
    /// What a screen reader reads for it: the card's sentence.
    alt: String,
    /// The first frame, once decoded.
    still: Option<Arc<RenderImage>>,
    /// The animation's frames, once decoded.
    frames: Option<Arc<RenderImage>>,
    /// The frame shown while it plays or after.
    frame: usize,
    /// Times it played through.
    plays: u8,
    play: Play,
    /// Plays by itself once on screen: Windows' animation effects are on.
    autoplay: bool,
    /// A decode is running (one at a time).
    decoding: bool,
    /// The first frame didn't decode: not tried again.
    still_failed: bool,
    /// The animation didn't decode: there is nothing to play.
    broken: bool,
    /// Set by every frame that draws the picture on screen; a tick that finds it unset waits.
    seen: Rc<Cell<bool>>,
    /// Waiting because it wasn't on screen at its last tick (not paused by the button).
    away: bool,
    frame_timer: Option<Task<()>>,
    decode_task: Option<Task<()>>,
    _release: Subscription,
}

impl CardMedia {
    pub(crate) fn new(ix: usize, media: Media, alt: String, cx: &mut Context<Self>) -> Self {
        Self {
            ix,
            media,
            alt,
            still: None,
            frames: None,
            frame: 0,
            plays: 0,
            play: Play::Still,
            autoplay: crate::motion::enabled(),
            decoding: false,
            still_failed: false,
            broken: false,
            seen: Rc::new(Cell::new(false)),
            away: false,
            frame_timer: None,
            decode_task: None,
            // The page closed: out of memory and out of every window's GPU atlas.
            _release: cx.on_release(|this, cx| {
                for image in [this.still.take(), this.frames.take()]
                    .into_iter()
                    .flatten()
                {
                    crate::media::drop_image_later(image, cx);
                }
            }),
        }
    }

    /// There is an animation to play.
    const fn can_play(&self) -> bool {
        self.media.animated.is_some() && !self.broken
    }

    /// Something waits for the picture to be on screen: its first frame to decode, the animation
    /// to start by itself, or to go on after it was away.
    fn waits_for_screen(&self) -> bool {
        !self.decoding
            && ((self.still.is_none() && self.media.still.is_some() && !self.still_failed)
                || (self.autoplay && self.play == Play::Still && self.can_play())
                || (self.away && self.play == Play::Playing))
    }

    /// Drawn on screen while [`Self::waits_for_screen`].
    fn on_screen(&mut self, cx: &mut Context<Self>) {
        if self.decoding {
            return;
        }
        if self.still.is_none() && self.media.still.is_some() && !self.still_failed {
            self.decode(false, cx);
        } else if self.autoplay && self.play == Play::Still {
            self.start(cx);
        } else if self.away && self.play == Play::Playing {
            self.away = false;
            self.schedule(cx);
        }
    }

    /// From the first frame.
    fn start(&mut self, cx: &mut Context<Self>) {
        if !self.can_play() {
            return;
        }
        self.play = Play::Playing;
        self.frame = 0;
        self.plays = 0;
        self.away = false;
        // It is on screen: it was just drawn there, or its button was pressed.
        self.seen.set(true);
        if self.frames.is_some() {
            self.schedule(cx);
        } else if !self.decoding {
            self.decode(true, cx);
        }
        cx.notify();
    }

    /// The button: play, pause, or play again.
    fn press(&mut self, cx: &mut Context<Self>) {
        match self.play {
            Play::Playing => {
                self.play = Play::Paused;
                self.frame_timer = None;
            }
            Play::Paused => {
                self.play = Play::Playing;
                self.away = false;
                self.seen.set(true);
                self.schedule(cx);
            }
            Play::Still | Play::Done => self.start(cx),
        }
        cx.notify();
    }

    /// Decodes the animation or the first frame in the background.
    fn decode(&mut self, animation: bool, cx: &mut Context<Self>) {
        let bytes = if animation {
            self.media.animated.clone()
        } else {
            self.media.still.clone()
        };
        let Some(bytes) = bytes else {
            return;
        };
        self.decoding = true;
        let task = cx.background_spawn(async move {
            if animation {
                decode_animation(&bytes)
            } else {
                decode_still(&bytes)
            }
        });
        self.decode_task = Some(cx.spawn(async move |this, cx| {
            let image = task.await;
            let _ = this.update(cx, |media, cx| media.decoded(animation, image, cx));
        }));
    }

    fn decoded(
        &mut self,
        animation: bool,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        self.decoding = false;
        if animation {
            self.broken = image.is_none();
            self.frames = image;
            if self.broken {
                self.play = Play::Still;
            } else if self.play == Play::Playing {
                self.schedule(cx);
            }
        } else {
            self.still_failed = image.is_none();
            self.still = image;
            if self.play == Play::Playing && self.frames.is_none() {
                // Pressed while the first frame was decoding.
                self.decode(true, cx);
            } else if self.autoplay && self.play == Play::Still {
                self.start(cx);
            }
        }
        cx.notify();
    }

    /// The next frame after this one's time.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        let Some(frames) = &self.frames else {
            return;
        };
        let delay = Duration::from(frames.delay(self.frame)).max(MIN_FRAME);
        self.frame_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, Self::tick);
        }));
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let Some(count) = self.frames.as_ref().map(|f| f.frame_count()) else {
            return;
        };
        if self.play != Play::Playing {
            return;
        }
        // Not drawn on screen since the last frame: wait until it is ([`Self::on_screen`]).
        if !self.seen.replace(false) {
            self.away = true;
            return;
        }
        if self.frame + 1 < count {
            self.frame += 1;
        } else {
            self.plays += 1;
            if self.plays >= PLAYS {
                self.play = Play::Done;
                cx.notify();
                return;
            }
            self.frame = 0;
        }
        cx.notify();
        self.schedule(cx);
    }
}

impl Render for CardMedia {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::redraw::drawing(cx.entity_id());
        let ix = self.ix;
        let (image, frame) = match (&self.frames, self.play) {
            (Some(frames), Play::Playing | Play::Paused | Play::Done) => {
                (Some(Arc::clone(frames)), self.frame)
            }
            _ => (self.still.clone(), 0),
        };
        let seen = Rc::clone(&self.seen);
        let wake = self.waits_for_screen();
        let this = cx.entity().downgrade();
        // The card's top corners: the picture is its top edge.
        let radius = theme::r_8();
        let picture = canvas(
            move |bounds, window, cx| {
                if window.content_mask().bounds.intersects(&bounds) {
                    seen.set(true);
                    if wake {
                        cx.defer(move |cx| {
                            let _ = this.update(cx, Self::on_screen);
                        });
                    }
                }
            },
            move |bounds, (), window, _| {
                let Some(image) = image else {
                    return;
                };
                let fit = ObjectFit::Cover.get_bounds(bounds, image.size(frame));
                let corners = Corners {
                    top_left: radius,
                    top_right: radius,
                    ..Corners::default()
                };
                if let Err(err) = window.paint_image(bounds, fit, corners, image, frame, false) {
                    log::debug!("What's new picture not drawn: {err}");
                }
            },
        )
        .absolute()
        .size_full();
        let control = self.can_play().then(|| {
            let (icon, label) = match self.play {
                Play::Playing => (Icon::Pause, t!("whats_new.pause")),
                Play::Done => (Icon::Refresh, t!("whats_new.replay")),
                Play::Still | Play::Paused => (Icon::PlayBadge, t!("whats_new.play")),
            };
            div()
                .absolute()
                .bottom(theme::s_8())
                .right(theme::s_8())
                .rounded(theme::r_8())
                .bg(theme::overlay())
                .shadow(theme::elev_1())
                .child(
                    crate::components::IconButton::new(
                        ("whats-new-media-play", ix),
                        icon,
                        label.into_owned(),
                    )
                    .size(crate::components::IconButtonSize::Medium)
                    .quiet()
                    .key_stop()
                    .selector(format!("whats-new-media-play-{ix}"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.press(cx))),
                )
        });
        div()
            .id(("whats-new-media", ix))
            .debug_selector(move || format!("whats-new-media-{ix}"))
            // Read as its sentence; the animation itself says nothing.
            .a11y(gpui::Role::Image, self.alt.clone())
            .relative()
            .w_full()
            .aspect_ratio(16. / 9.)
            .bg(theme::wash())
            .child(picture)
            .children(control)
    }
}

/// `frame` in the BGRA order GPUI draws.
fn bgra(mut frame: image::Frame) -> image::Frame {
    for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    frame
}

/// The first frame, a PNG.
fn decode_still(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    let frame = bgra(image::Frame::new(image.into_rgba8()));
    Some(Arc::new(RenderImage::new(vec![frame])))
}

/// An animated WebP's frames, at most [`MAX_FRAMES`] (a still WebP: its one frame).
fn decode_animation(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    use image::AnimationDecoder as _;
    let mut decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let frames: Vec<image::Frame> = if decoder.has_animation() {
        // What a frame doesn't cover stays clear, as in GPUI's own decoder.
        if let Err(err) = decoder.set_background_color(image::Rgba([0, 0, 0, 0])) {
            log::debug!("What's new picture background: {err}");
        }
        decoder
            .into_frames()
            .take(MAX_FRAMES)
            .filter_map(Result::ok)
            .map(bgra)
            .collect()
    } else {
        let image = image::DynamicImage::from_decoder(decoder).ok()?;
        vec![bgra(image::Frame::new(image.into_rgba8()))]
    };
    (!frames.is_empty()).then(|| Arc::new(RenderImage::new(frames)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `width` by `height` picture in `format`, all one color.
    fn encoded(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn pictures_decode_in_the_order_gpui_draws() {
        let still = decode_still(&encoded(16, 9, image::ImageFormat::Png)).unwrap();
        assert_eq!(still.frame_count(), 1);
        // Red and blue change places.
        assert_eq!(&still.as_bytes(0).unwrap()[..4], &[30, 20, 10, 255]);
        // A WebP without animation is its one frame.
        let webp = decode_animation(&encoded(16, 9, image::ImageFormat::WebP)).unwrap();
        assert_eq!(webp.frame_count(), 1);
        assert!(decode_still(b"not a picture").is_none());
        assert!(decode_animation(b"not a picture").is_none());
    }
}
