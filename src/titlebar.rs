//! The title bar the app draws where the compositor draws no frame: GNOME
//! and weston, which offer no xdg-decoration (src/window.rs asks for one
//! and draws this only when the answer is client-side). Elsewhere nothing
//! here runs.
//!
//! It's the keypad's look: the theme's background, the title in
//! foreground, and Minimise, Maximise and Close as 44 px buttons with
//! function-coloured glyphs, the key fill on hover and key-held while
//! pressed, and the keypad's focus ring. While the window is inactive the
//! title and glyphs are muted. Every colour and size is a token
//! (design/tokens.json); the contrast pairs are checked there.
//!
//! The bar sits on top of the calculator, which keeps its own layout below
//! it. Dragging the title moves the window, dragging within `RESIZE_EDGE`
//! of the window's edge resizes it, and the buttons are in the keyboard's
//! Tab order and the screen reader's tree after the keypad.

use crate::render::{Canvas, Color, Face, Fonts};
use crate::tokens::{radius, size, spacing, type_scale};
use crate::ui::{self, Palette, View};

const HEIGHT: f32 = size::TITLE_BAR;
const GLYPH: f32 = size::TITLE_BAR_GLYPH;
const STROKE: f32 = size::TITLE_BAR_STROKE;
const TITLE_SIZE: f32 = type_scale::app::TITLE;
const PADDING: f32 = spacing::WINDOW_PADDING;
const RADIUS: f32 = radius::KEY_RADIUS;
const FOCUS_WIDTH: f32 = size::FOCUS_WIDTH;
const FOCUS_OFFSET: f32 = spacing::FOCUS_OFFSET;
/// Inside the window's padding, so a drag that resizes never starts on a
/// key.
pub const RESIZE_EDGE: f32 = size::RESIZE_EDGE;
const _: () = assert!(RESIZE_EDGE < PADDING);

/// A button on the bar, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Minimise,
    Maximise,
    Close,
}

const ORDER: [Button; 3] = [Button::Minimise, Button::Maximise, Button::Close];

/// The window's state as the compositor last configured it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    /// What the compositor offers (xdg_toplevel's wm_capabilities). Close
    /// is always there.
    pub can_minimise: bool,
    pub can_maximise: bool,
    pub maximized: bool,
    /// Whether the window is the active one: inactive, the bar is muted.
    pub active: bool,
    /// Whether dragging the edges resizes: not while maximized, tiled or
    /// fullscreen.
    pub resizable: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            can_minimise: true,
            can_maximise: true,
            maximized: false,
            active: true,
            resizable: true,
        }
    }
}

/// A window edge or corner to resize from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// What's under the pointer, outside the calculator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Button(Button),
    /// The rest of the bar: dragging it moves the window.
    Title,
    Edge(Edge),
}

/// How the bar's buttons look right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Looks {
    /// Under the pointer.
    pub hover: Option<Button>,
    /// Held down with the pointer. (Space and Enter press at once.)
    pub pressed: Option<Button>,
    /// With keyboard focus, when the ring shows.
    pub focus: Option<Button>,
}

/// The logical height the bar takes at this scale: its height snapped to
/// whole buffer pixels, as drawn, so the calculator below lines up with
/// what's hit-tested.
pub fn offset(text_scale: f32, scale: f32) -> f32 {
    (height(text_scale) * scale).round() / scale
}

/// The bar's logical height at this text scale. Larger text never makes
/// it, or its buttons, smaller than 44 px.
pub fn height(text_scale: f32) -> f32 {
    HEIGHT * text_scale.max(1.0)
}

impl Bar {
    /// The buttons shown, left to right.
    pub fn buttons(&self) -> impl Iterator<Item = Button> + '_ {
        ORDER.into_iter().filter(|&b| match b {
            Button::Minimise => self.can_minimise,
            Button::Maximise => self.can_maximise,
            Button::Close => true,
        })
    }

    /// The buttons shown, left to right, without allocating: the first
    /// `n` of the array.
    fn shown(&self) -> ([Button; 3], usize) {
        let mut out = [Button::Close; 3];
        let mut n = 0;
        for b in self.buttons() {
            out[n] = b;
            n += 1;
        }
        (out, n)
    }

    /// What a screen reader calls the button: Maximise says what it does
    /// now.
    pub fn name(&self, button: Button) -> &'static str {
        match button {
            Button::Minimise => "Minimise",
            Button::Maximise if self.maximized => "Restore",
            Button::Maximise => "Maximise",
            Button::Close => "Close",
        }
    }

    /// The button's rectangle (x, y, width, height) in logical pixels, in a
    /// window `width` wide; None when it isn't shown. The buttons are
    /// square, flush with the bar's top and right.
    pub fn rect(
        &self,
        button: Button,
        width: f32,
        text_scale: f32,
    ) -> Option<(f32, f32, f32, f32)> {
        let side = height(text_scale);
        let (shown, n) = self.shown();
        let at = shown[..n].iter().position(|&b| b == button)?;
        let from_right = (n - at) as f32;
        Some((width - from_right * side, 0.0, side, side))
    }

    /// What's at logical (x, y) in a window of `size`, or None for the
    /// calculator below the bar. Buttons win over the edges, so Close keeps
    /// its corner.
    pub fn hit(
        &self,
        (width, height_): (f32, f32),
        text_scale: f32,
        (x, y): (f32, f32),
    ) -> Option<Hit> {
        for button in self.buttons() {
            if let Some((bx, by, bw, bh)) = self.rect(button, width, text_scale)
                && x >= bx
                && x < bx + bw
                && y >= by
                && y < by + bh
            {
                return Some(Hit::Button(button));
            }
        }
        if self.resizable {
            let (left, right) = (x < RESIZE_EDGE, x >= width - RESIZE_EDGE);
            let (top, bottom) = (y < RESIZE_EDGE, y >= height_ - RESIZE_EDGE);
            let edge = match (top, bottom, left, right) {
                (true, _, true, _) => Some(Edge::TopLeft),
                (true, _, _, true) => Some(Edge::TopRight),
                (_, true, true, _) => Some(Edge::BottomLeft),
                (_, true, _, true) => Some(Edge::BottomRight),
                (true, ..) => Some(Edge::Top),
                (_, true, ..) => Some(Edge::Bottom),
                (_, _, true, _) => Some(Edge::Left),
                (_, _, _, true) => Some(Edge::Right),
                _ => None,
            };
            if let Some(edge) = edge {
                return Some(Hit::Edge(edge));
            }
        }
        (y < height(text_scale)).then_some(Hit::Title)
    }

    /// The button after `from` in Tab order (`forward`) or before it; None
    /// past either end, where focus goes back to the keypad.
    pub fn step(&self, from: Option<Button>, forward: bool) -> Option<Button> {
        let (shown, n) = self.shown();
        let shown = &shown[..n];
        let at = match from {
            None if forward => return shown.first().copied(),
            None => return shown.last().copied(),
            Some(b) => shown.iter().position(|&s| s == b)?,
        };
        if forward {
            shown.get(at + 1).copied()
        } else {
            at.checked_sub(1).and_then(|i| shown.get(i).copied())
        }
    }

    /// Draws the bar into `canvas`, which covers the bar's rows only.
    /// `scale` is buffer pixels per logical pixel.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        fonts: &mut Fonts,
        palette: &Palette,
        looks: Looks,
        width: f32,
        scale: f32,
        text_scale: f32,
    ) {
        let s = |v: f32| v * scale;
        let k = text_scale.max(1.0);
        let bar = s(height(text_scale));
        canvas.fill(palette.background);
        let ink = if self.active {
            palette.function
        } else {
            palette.muted
        };

        // The title, left, shrunk to fit before the buttons.
        let first = self
            .buttons()
            .next()
            .and_then(|b| self.rect(b, width, text_scale))
            .map_or(width, |r| r.0);
        let room = s(first - 2.0 * PADDING);
        if room > 0.0 {
            let title = crate::window::TITLE;
            let preferred = s(TITLE_SIZE * text_scale);
            let size = fonts.fit(Face::Regular, preferred, 1.0, title, room);
            let th = fonts.digit_height(Face::Regular, size);
            let colour = if self.active {
                palette.foreground
            } else {
                palette.muted
            };
            canvas.text(
                fonts,
                Face::Regular,
                size,
                title,
                (s(PADDING), ((bar + th) / 2.0).round()),
                colour,
            );
        }

        for button in self.buttons() {
            let Some((x, y, w, h)) = self.rect(button, width, text_scale) else {
                continue;
            };
            let (px, py) = (s(x).round(), s(y).round());
            let (pw, ph) = (s(x + w).round() - px, s(y + h).round() - py);
            let fill = if looks.pressed == Some(button) {
                Some(palette.key_pressed)
            } else if looks.hover == Some(button) {
                Some(palette.key)
            } else {
                None
            };
            if let Some(fill) = fill {
                canvas.rounded_rect(px, py, pw, ph, s(RADIUS), fill);
            }
            if looks.focus == Some(button) {
                ring(canvas, (px, py, pw, ph), scale, palette.focus);
            }
            glyph(
                canvas,
                button,
                self.maximized,
                (px + pw / 2.0, py + ph / 2.0),
                (s(GLYPH * k)).round(),
                (s(STROKE * k)).round().max(1.0),
                // On a fill, function: the theme guarantees it there
                // (Palette::new), and muted isn't checked on keys.
                if fill.is_some() {
                    palette.function
                } else {
                    ink
                },
            );
        }
    }
}

/// Where keyboard focus is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    /// The key it's on, or was last on while a bar button has it.
    pub key: Option<(usize, usize)>,
    /// The bar's button it's on; then no key has it.
    pub button: Option<Button>,
    /// Whether the ring shows: from the first Tab or arrow to the next
    /// click.
    pub showing: bool,
}

/// Where focus goes on a Tab, Shift+Tab or arrow. The first press only
/// shows where it is (the last key clicked, else the first key). Tab order
/// is the keypad in reading order, then, with a bar, its buttons, then
/// back to the first key. On the bar, Left and Right step along it and
/// stop at its ends, and Down goes to the key below.
pub fn move_focus(bar: Option<&Bar>, from: Focus, how: ui::Move) -> Focus {
    let moved = |key, button| Focus {
        key,
        button,
        showing: true,
    };
    if !from.showing {
        return match from.button {
            Some(_) => moved(from.key, from.button),
            None => moved(
                Some(from.key.unwrap_or_else(|| ui::move_focus(None, how))),
                None,
            ),
        };
    }
    let Some(bar) = bar else {
        return moved(Some(ui::move_focus(from.key, how)), None);
    };
    let (rows, cols) = (ui::KEYS.len(), ui::KEYS[0].len());
    let (first, last) = ((0, 0), (rows - 1, cols - 1));
    if let Some(button) = from.button {
        return match how {
            ui::Move::Next | ui::Move::Previous => {
                let forward = how == ui::Move::Next;
                match bar.step(Some(button), forward) {
                    Some(next) => moved(from.key, Some(next)),
                    None => moved(Some(if forward { first } else { last }), None),
                }
            }
            ui::Move::Left | ui::Move::Right => {
                let next = bar.step(Some(button), how == ui::Move::Right);
                moved(from.key, next.or(Some(button)))
            }
            ui::Move::Down => moved(Some((0, cols - 1)), None),
            ui::Move::Up => moved(from.key, Some(button)),
        };
    }
    match (how, from.key) {
        (ui::Move::Next, Some(cell)) if cell == last => moved(from.key, bar.step(None, true)),
        (ui::Move::Previous, Some(cell)) if cell == first => moved(from.key, bar.step(None, false)),
        _ => moved(Some(ui::move_focus(from.key, how)), None),
    }
}

/// Draws the whole window into `bytes`, an ARGB8888 buffer of `pixels`
/// (width, height): the bar on top when there is one, and the calculator
/// in the rows left below it, laid out for their logical height. `size`
/// is the window's logical size and `scale` buffer pixels per logical
/// pixel. src/window.rs and `--render` both draw through this.
#[allow(clippy::too_many_arguments)]
pub fn draw_window(
    bytes: &mut [u8],
    (pw, ph): (usize, usize),
    fonts: &mut Fonts,
    palette: &Palette,
    view: &View,
    (width, _): (f32, f32),
    scale: f32,
    bar: Option<(&Bar, Looks)>,
) {
    let bar_px = match bar {
        Some(_) => ((offset(view.text_scale, scale) * scale).round() as usize).min(ph),
        None => 0,
    };
    let (top, rest) = bytes.split_at_mut(bar_px * pw * 4);
    if let Some((bar, looks)) = bar {
        let mut canvas = Canvas::new(top, pw, bar_px);
        bar.draw(
            &mut canvas,
            fonts,
            palette,
            looks,
            width,
            scale,
            view.text_scale,
        );
    }
    let mut canvas = Canvas::new(rest, pw, ph - bar_px);
    ui::draw(
        &mut canvas,
        fonts,
        palette,
        view,
        (width, (ph - bar_px) as f32 / scale),
        scale,
    );
}

/// The focus ring, inside the button: the keypad's width and gap, inset
/// so it stays on the bar.
fn ring(canvas: &mut Canvas, (px, py, pw, ph): (f32, f32, f32, f32), scale: f32, color: Color) {
    let gap = (FOCUS_OFFSET * scale).round();
    let width = (FOCUS_WIDTH * scale).round().max(1.0);
    let (x0, y0, x1, y1) = (px + gap, py + gap, px + pw - gap, py + ph - gap);
    canvas.rounded_rect(x0, y0, x1 - x0, width, 0.0, color);
    canvas.rounded_rect(x0, y1 - width, x1 - x0, width, 0.0, color);
    canvas.rounded_rect(x0, y0, width, y1 - y0, 0.0, color);
    canvas.rounded_rect(x1 - width, y0, width, y1 - y0, 0.0, color);
}

/// A button's glyph, `side` pixels square around `centre`, in lines
/// `stroke` wide: a bar, a square (two overlapping ones to restore), or a
/// cross.
fn glyph(
    canvas: &mut Canvas,
    button: Button,
    maximized: bool,
    (cx, cy): (f32, f32),
    side: f32,
    stroke: f32,
    color: Color,
) {
    // Whole pixels, so straight lines with an odd stroke stay crisp.
    let half = (side / 2.0).round();
    let snap = |v: f32| v.round() + if stroke as u32 % 2 == 1 { 0.5 } else { 0.0 };
    let (l, t, r, b) = (
        snap(cx - half),
        snap(cy - half),
        snap(cx + half),
        snap(cy + half),
    );
    let square = |canvas: &mut Canvas, l: f32, t: f32, r: f32, b: f32| {
        let o = stroke / 2.0;
        canvas.line((l - o, t), (r + o, t), stroke, color);
        canvas.line((l - o, b), (r + o, b), stroke, color);
        canvas.line((l, t), (l, b), stroke, color);
        canvas.line((r, t), (r, b), stroke, color);
    };
    match button {
        Button::Minimise => canvas.line((l, b), (r, b), stroke, color),
        Button::Maximise if maximized => {
            // The window behind, then the one in front.
            let step = (side / 4.0).round();
            canvas.line((l + step, t), (r, t), stroke, color);
            canvas.line((r, t), (r, b - step), stroke, color);
            square(canvas, l, t + step, r - step, b);
        }
        Button::Maximise => square(canvas, l, t, r, b),
        Button::Close => {
            canvas.line((l, t), (r, b), stroke, color);
            canvas.line((r, t), (l, b), stroke, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::contrast;

    const W: f32 = 320.0;
    const H: f32 = 524.0;

    #[test]
    fn buttons_are_44_px_squares_flush_right() {
        let bar = Bar::default();
        assert_eq!(
            bar.buttons().collect::<Vec<_>>(),
            [Button::Minimise, Button::Maximise, Button::Close]
        );
        assert_eq!(
            bar.rect(Button::Close, W, 1.0),
            Some((276.0, 0.0, 44.0, 44.0))
        );
        assert_eq!(
            bar.rect(Button::Maximise, W, 1.0),
            Some((232.0, 0.0, 44.0, 44.0))
        );
        assert_eq!(
            bar.rect(Button::Minimise, W, 1.0),
            Some((188.0, 0.0, 44.0, 44.0))
        );
        // Smaller text never shrinks them; larger text grows them.
        assert_eq!(
            bar.rect(Button::Close, W, 0.75),
            Some((276.0, 0.0, 44.0, 44.0))
        );
        assert_eq!(
            bar.rect(Button::Close, W, 1.5),
            Some((254.0, 0.0, 66.0, 66.0))
        );
    }

    #[test]
    fn only_what_the_compositor_offers_is_shown() {
        let bar = Bar {
            can_minimise: false,
            can_maximise: false,
            ..Bar::default()
        };
        assert_eq!(bar.buttons().collect::<Vec<_>>(), [Button::Close]);
        assert_eq!(bar.rect(Button::Minimise, W, 1.0), None);
        assert_eq!(
            bar.rect(Button::Close, W, 1.0),
            Some((276.0, 0.0, 44.0, 44.0))
        );
    }

    #[test]
    fn maximise_is_named_for_what_it_does() {
        let mut bar = Bar::default();
        assert_eq!(bar.name(Button::Maximise), "Maximise");
        bar.maximized = true;
        assert_eq!(bar.name(Button::Maximise), "Restore");
    }

    #[test]
    fn hit_finds_buttons_title_edges_and_the_calculator() {
        let bar = Bar::default();
        let hit = |x, y| bar.hit((W, H), 1.0, (x, y));
        // Close keeps the top-right corner.
        assert_eq!(hit(319.0, 0.0), Some(Hit::Button(Button::Close)));
        assert_eq!(hit(250.0, 20.0), Some(Hit::Button(Button::Maximise)));
        assert_eq!(hit(190.0, 43.9), Some(Hit::Button(Button::Minimise)));
        assert_eq!(hit(100.0, 20.0), Some(Hit::Title));
        assert_eq!(hit(100.0, 2.0), Some(Hit::Edge(Edge::Top)));
        assert_eq!(hit(1.0, 1.0), Some(Hit::Edge(Edge::TopLeft)));
        assert_eq!(hit(1.0, 300.0), Some(Hit::Edge(Edge::Left)));
        assert_eq!(hit(319.0, 300.0), Some(Hit::Edge(Edge::Right)));
        assert_eq!(hit(160.0, 523.0), Some(Hit::Edge(Edge::Bottom)));
        assert_eq!(hit(319.0, 523.0), Some(Hit::Edge(Edge::BottomRight)));
        assert_eq!(hit(0.0, 523.0), Some(Hit::Edge(Edge::BottomLeft)));
        // Below the bar and inside the edges: the calculator's.
        assert_eq!(hit(160.0, 44.0), None);
        assert_eq!(hit(160.0, 300.0), None);
    }

    #[test]
    fn a_maximized_window_has_no_resize_edges() {
        let bar = Bar {
            maximized: true,
            resizable: false,
            ..Bar::default()
        };
        assert_eq!(bar.hit((W, H), 1.0, (100.0, 2.0)), Some(Hit::Title));
        assert_eq!(bar.hit((W, H), 1.0, (1.0, 300.0)), None);
    }

    #[test]
    fn tab_goes_from_the_keypad_through_the_bar_and_back() {
        use ui::Move::*;
        let bar = Bar::default();
        let at = |key, button| Focus {
            key: Some(key),
            button,
            showing: true,
        };
        let go = |from, how| move_focus(Some(&bar), from, how);
        // The first press shows focus where it is.
        let hidden = Focus {
            key: None,
            button: None,
            showing: false,
        };
        assert_eq!(go(hidden, Next), at((0, 0), None));
        // Tab from the last key to the bar, along it, and back to the first.
        let mut focus = go(at((4, 2), None), Next);
        assert_eq!(focus, at((4, 3), None));
        let mut seen = Vec::new();
        for _ in 0..4 {
            focus = go(focus, Next);
            seen.push(focus.button);
        }
        assert_eq!(
            seen,
            [
                Some(Button::Minimise),
                Some(Button::Maximise),
                Some(Button::Close),
                None
            ]
        );
        assert_eq!(focus, at((0, 0), None));
        // Shift+Tab from the first key goes to Close, and back to the last key.
        let focus = go(at((0, 0), None), Previous);
        assert_eq!(focus.button, Some(Button::Close));
        let focus = go(go(go(focus, Previous), Previous), Previous);
        assert_eq!(focus, at((4, 3), None));
        // Arrows on the bar stop at its ends; Down leaves for the keypad.
        let on_close = at((4, 3), Some(Button::Close));
        assert_eq!(go(on_close, Right), on_close);
        assert_eq!(go(on_close, Left).button, Some(Button::Maximise));
        assert_eq!(go(on_close, Down), at((0, 3), None));
        // Without a bar, Tab wraps on the keypad as before.
        assert_eq!(move_focus(None, at((4, 3), None), Next), at((0, 0), None));
    }

    #[test]
    fn tab_steps_through_the_buttons_then_off_the_ends() {
        let bar = Bar::default();
        assert_eq!(bar.step(None, true), Some(Button::Minimise));
        assert_eq!(
            bar.step(Some(Button::Minimise), true),
            Some(Button::Maximise)
        );
        assert_eq!(bar.step(Some(Button::Close), true), None);
        assert_eq!(bar.step(None, false), Some(Button::Close));
        assert_eq!(bar.step(Some(Button::Minimise), false), None);
        let only_close = Bar {
            can_minimise: false,
            can_maximise: false,
            ..Bar::default()
        };
        assert_eq!(only_close.step(None, true), Some(Button::Close));
        assert_eq!(only_close.step(Some(Button::Close), true), None);
    }

    /// WCAG 2.2 AA for every colour the bar draws, in both built-in
    /// palettes: the title is text (4.5:1); glyphs and the ring are
    /// non-text (3:1).
    #[test]
    fn the_bar_meets_aa_in_both_built_in_palettes() {
        for (name, p) in [("dark", Palette::default()), ("light", Palette::light())] {
            let check = |what: &str, a, b, min: f32| {
                let ratio = contrast(a, b);
                assert!(ratio >= min, "{name}: {what} {ratio:.2} < {min}");
            };
            check("title", p.foreground, p.background, 4.5);
            check("inactive title", p.muted, p.background, 4.5);
            check("glyph", p.function, p.background, 3.0);
            check("glyph on hover", p.function, p.key, 3.0);
            check("glyph pressed", p.function, p.key_pressed, 3.0);
            check("inactive glyph", p.muted, p.background, 3.0);
            check("focus ring", p.focus, p.background, 3.0);
        }
    }

    fn drawn(looks: Looks, bar: Bar) -> (Vec<u8>, usize, usize) {
        let (w, h) = (W as usize, HEIGHT as usize);
        let mut bytes = vec![0u8; w * h * 4];
        let mut canvas = Canvas::new(&mut bytes, w, h);
        let mut fonts = Fonts::load();
        bar.draw(
            &mut canvas,
            &mut fonts,
            &Palette::default(),
            looks,
            W,
            1.0,
            1.0,
        );
        (bytes, w, h)
    }

    fn at(bytes: &[u8], w: usize, (x, y): (usize, usize)) -> [u8; 4] {
        bytes[(y * w + x) * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn hover_pressed_and_focus_are_drawn() {
        let p = Palette::default();
        let (plain, w, _) = drawn(Looks::default(), Bar::default());
        // A corner of Close, clear of its glyph: the background.
        assert_eq!(at(&plain, w, (280, 6)), p.background.pixel());
        let (hover, ..) = drawn(
            Looks {
                hover: Some(Button::Close),
                ..Looks::default()
            },
            Bar::default(),
        );
        assert_eq!(at(&hover, w, (280, 6)), p.key.pixel());
        let (pressed, ..) = drawn(
            Looks {
                hover: Some(Button::Close),
                pressed: Some(Button::Close),
                ..Looks::default()
            },
            Bar::default(),
        );
        assert_eq!(at(&pressed, w, (280, 6)), p.key_pressed.pixel());
        // The ring: 2 px in from the button's edge, 2 px wide.
        let (focused, ..) = drawn(
            Looks {
                focus: Some(Button::Close),
                ..Looks::default()
            },
            Bar::default(),
        );
        assert_eq!(at(&focused, w, (276 + 2, 20)), p.focus.pixel());
        assert_eq!(at(&focused, w, (276 + 3, 20)), p.focus.pixel());
        assert_eq!(at(&focused, w, (276 + 4, 20)), p.background.pixel());
        // The glyph's centre, on the cross: drawn in function.
        assert_eq!(at(&plain, w, (298, 22)), p.function.pixel());
    }

    #[test]
    fn a_hovered_glyph_is_function_even_when_inactive() {
        // Muted is only checked on the background, not on the key fill.
        let p = Palette::default();
        let bar = Bar {
            active: false,
            ..Bar::default()
        };
        let (bytes, w, _) = drawn(
            Looks {
                hover: Some(Button::Close),
                ..Looks::default()
            },
            bar,
        );
        assert_eq!(at(&bytes, w, (298, 22)), p.function.pixel());
    }

    #[test]
    fn the_offset_is_whole_buffer_rows() {
        // At 110% the bar takes 48 rows, so the calculator starts 48 / 1.1
        // logical pixels down, not 44.
        for scale in [1.0, 1.1, 1.25, 1.5, 1.75, 2.0] {
            let rows = offset(1.0, scale) * scale;
            assert!((rows - rows.round()).abs() < 1e-3, "{scale}: {rows}");
        }
        assert_eq!((offset(1.0, 1.1) * 1.1).round(), 48.0);
    }

    #[test]
    fn an_inactive_bar_is_muted() {
        let p = Palette::default();
        let bar = Bar {
            active: false,
            ..Bar::default()
        };
        let (bytes, w, _) = drawn(Looks::default(), bar);
        assert_eq!(at(&bytes, w, (298, 22)), p.muted.pixel());
    }
}
