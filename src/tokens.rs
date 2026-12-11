//! Generated from design/tokens.json by design/build (design-gen 2.1.0) — don't edit.
//!
//! Alias Calc's design tokens. Colours are sRGB `0xRRGGBB`, one module per theme.

#![allow(dead_code)]

/// The aliasOS default (built-in, dark) theme's colours.
pub mod aliasos {
    /// Theme input. The window's ground, and the website's page. Read from background in colors.toml; these values are the built-in palettes (Palette::default and Palette::light, src/ui.rs).
    pub const BACKGROUND: u32 = 0x131A1F;

    /// Theme input, made readable on background, key and key-held. The result, digits and the focus ring in the app; headings and body text on the website.
    pub const FOREGROUND: u32 = 0xD8DDE0;

    /// Theme input (accent, else color4, else foreground). The = key's fill, and on the website the primary button's fill and links on background.
    pub const ACCENT: u32 = 0x7F96A1;

    /// Derived: background 65% of the way to foreground, made readable on background. The expression line; on the website secondary text, captions and the secondary button's border.
    pub const MUTED: u32 = 0x93999C;

    /// Derived: muted made readable on key and key-held. The C, ±, % and ⌫ labels; on the website comments in code blocks.
    pub const FUNCTION: u32 = 0xA2A7AA;

    /// Derived: accent made readable on key and key-held. The ÷ × − + labels; on the website the $ prompt in code blocks.
    pub const OPERATOR: u32 = 0x96A9B2;

    /// Derived: background 8% towards foreground (6% on a light theme). Key fills; on the website cards, code blocks and the secondary button's fill, and 1 px dividers.
    pub const KEY: u32 = 0x232A2E;

    /// Derived: background 18% towards foreground (14% light). A held key; on the website a hovered or pressed secondary button.
    pub const KEY_HELD: u32 = 0x363D42;

    /// Derived: background or foreground, whichever reads better on accent, made readable on it. The = label; the primary button's text on the website.
    pub const ON_ACCENT: u32 = 0x131A1F;

    /// Derived: accent 25% away from on-accent (lighter under a dark label). A held =; the primary button hovered or pressed on the website.
    pub const ACCENT_HELD: u32 = 0x9FB0B9;

    /// Derived: accent made readable on background. "Copied" in place of the expression line.
    pub const NOTICE: u32 = 0x7F96A1;

    /// The app icon's tile (packaging/icons/com.aliasproject.calc.svg). Icon and favicon only, never UI.
    pub const ICON_TILE: u32 = 0x26262A;

    /// The icon's corner: amber, Alias Calc's colour in the Alias app family. Icon and favicon only, never UI or text.
    pub const ICON_CORNER: u32 = 0xFFB545;

    /// The four operators drawn on the icon tile. Icon only.
    pub const ICON_GLYPH: u32 = 0xF4F4F2;
}

/// The built-in light theme's colours.
pub mod light {
    /// Theme input. The window's ground, and the website's page. Read from background in colors.toml; these values are the built-in palettes (Palette::default and Palette::light, src/ui.rs).
    pub const BACKGROUND: u32 = 0xD8DDE0;

    /// Theme input, made readable on background, key and key-held. The result, digits and the focus ring in the app; headings and body text on the website.
    pub const FOREGROUND: u32 = 0x131A1F;

    /// Theme input (accent, else color4, else foreground). The = key's fill, and on the website the primary button's fill and links on background.
    pub const ACCENT: u32 = 0x7F96A1;

    /// Derived: background 65% of the way to foreground, made readable on background. The expression line; on the website secondary text, captions and the secondary button's border.
    pub const MUTED: u32 = 0x585E63;

    /// Derived: muted made readable on key and key-held. The C, ±, % and ⌫ labels; on the website comments in code blocks.
    pub const FUNCTION: u32 = 0x4A4F53;

    /// Derived: accent made readable on key and key-held. The ÷ × − + labels; on the website the $ prompt in code blocks.
    pub const OPERATOR: u32 = 0x455157;

    /// Derived: background 8% towards foreground (6% on a light theme). Key fills; on the website cards, code blocks and the secondary button's fill, and 1 px dividers.
    pub const KEY: u32 = 0xCCD1D4;

    /// Derived: background 18% towards foreground (14% light). A held key; on the website a hovered or pressed secondary button.
    pub const KEY_HELD: u32 = 0xBCC2C5;

    /// Derived: background or foreground, whichever reads better on accent, made readable on it. The = label; the primary button's text on the website.
    pub const ON_ACCENT: u32 = 0x131A1F;

    /// Derived: accent 25% away from on-accent (lighter under a dark label). A held =; the primary button hovered or pressed on the website.
    pub const ACCENT_HELD: u32 = 0x9FB0B9;

    /// Derived: accent made readable on background. "Copied" in place of the expression line.
    pub const NOTICE: u32 = 0x54636A;

    /// The app icon's tile (packaging/icons/com.aliasproject.calc.svg). Icon and favicon only, never UI.
    pub const ICON_TILE: u32 = 0x26262A;

    /// The icon's corner: amber, Alias Calc's colour in the Alias app family. Icon and favicon only, never UI or text.
    pub const ICON_CORNER: u32 = 0xFFB545;

    /// The four operators drawn on the icon tile. Icon only.
    pub const ICON_GLYPH: u32 = 0xF4F4F2;
}

/// The only family. The app compiles 9 KB subsets of Light and Regular into the binary (fonts/); the website self-hosts full JetBrains Mono woff2 files (OFL) in Light, Regular and SemiBold.
pub const MONO: &str = "JetBrains Mono";

/// Font sizes in px, by group; `<NAME>_WEIGHT` is the weight (400 regular, 700 bold).
pub mod type_scale {
    /// Logical px at the aliasOS default text size (12 px). Every size scales by base-size ÷ 12, from 0.75 to 2 (src/textsize.rs).
    pub mod app {
        /// The result (DISPLAY_SIZE). Shrinks to fit the width, down to result-min and further rather than clip a digit.
        pub const RESULT: f32 = 60.0;
        pub const RESULT_WEIGHT: f32 = 300.0;

        /// The smallest the result shrinks before it would clip (DISPLAY_MIN_SIZE).
        pub const RESULT_MIN: f32 = 16.0;
        pub const RESULT_MIN_WEIGHT: f32 = 300.0;

        /// The expression line and "Copied" (EXPRESSION_SIZE).
        pub const EXPRESSION: f32 = 18.0;
        pub const EXPRESSION_WEIGHT: f32 = 400.0;

        /// The smallest the expression line shrinks before it drops characters from the start behind … (EXPRESSION_MIN_SIZE).
        pub const EXPRESSION_MIN: f32 = 13.0;
        pub const EXPRESSION_MIN_WEIGHT: f32 = 400.0;

        /// Digit and function labels (KEY_SIZE), capped at half the key's height.
        pub const KEY_LABEL: f32 = 24.0;
        pub const KEY_LABEL_WEIGHT: f32 = 400.0;

        /// ÷ × − + = at KEY_SIZE × 1.3, since JetBrains Mono draws operators small next to its digits; 28.8 at the default window, from the half-height cap.
        pub const OPERATOR_LABEL: f32 = 31.2;
        pub const OPERATOR_LABEL_WEIGHT: f32 = 400.0;

        /// The window title in the title bar the app draws where the compositor draws no frame (src/titlebar.rs): foreground, or muted while the window is inactive.
        pub const TITLE: f32 = 14.0;
        pub const TITLE_WEIGHT: f32 = 400.0;
    }
}

/// Spacing, in px.
pub mod spacing {
    /// The window's padding around the display and keypad (PADDING, src/ui.rs).
    pub const WINDOW_PADDING: f32 = 12.0;

    /// Between keys, and between the display and the keypad (GAP).
    pub const KEY_GAP: f32 = 6.0;

    /// The focus ring's gap from its key, inside the 6 px between keys (FOCUS_OFFSET); the same on the website.
    pub const FOCUS_OFFSET: f32 = 2.0;
}

/// Corner radii, in px.
pub mod radius {
    /// Key corners (RADIUS, src/ui.rs), near the 2 px aliasOS windows use. On the website: buttons, cards, code blocks.
    pub const KEY_RADIUS: f32 = 4.0;
}

/// Fixed sizes, in px.
pub mod size {
    /// The width the window opens at (DEFAULT_SIZE, src/window.rs), scaled with the text size.
    pub const WINDOW_WIDTH: f32 = 320.0;

    /// The height the window opens at (DEFAULT_SIZE).
    pub const WINDOW_HEIGHT: f32 = 480.0;

    /// The narrowest the window goes (MIN_SIZE), chosen to keep key-min.
    pub const WINDOW_MIN_WIDTH: f32 = 260.0;

    /// The shortest the window goes (MIN_SIZE).
    pub const WINDOW_MIN_HEIGHT: f32 = 400.0;

    /// The smallest a key gets either way (MIN_KEY): the house touch-target rule. Also every website control's minimum height.
    pub const KEY_MIN: f32 = 44.0;

    /// The title bar the app draws where the compositor draws no frame (GNOME, weston): its height, and each button's width and height, at key-min (src/titlebar.rs). Scaled with the text size.
    pub const TITLE_BAR: f32 = 44.0;

    /// The side of the title bar's button glyphs, drawn as lines: Minimise's bar, Maximise's square, Close's cross (src/titlebar.rs). Scaled with the text size.
    pub const TITLE_BAR_GLYPH: f32 = 10.0;

    /// The width of the glyphs' lines, rounded to whole pixels at the window's scale.
    pub const TITLE_BAR_STROKE: f32 = 1.5;

    /// How far in from the window's edge a drag resizes it, where the app draws its own frame (src/titlebar.rs). Inside window-padding, so it never covers a key.
    pub const RESIZE_EDGE: f32 = 6.0;

    /// The focus ring's width, in foreground (FOCUS_WIDTH); the same on the website.
    pub const FOCUS_WIDTH: f32 = 2.0;
}

/// Durations, and easings as cubic Béziers `[x1, y1, x2, y2]`.
pub mod motion {
    use std::time::Duration;

    /// How long "Copied" shows (NOTICE_TIME, src/window.rs). No fade: it appears and goes.
    pub const NOTICE_TIME: Duration = Duration::from_millis(1200);

    /// Backspace repeat delay when the compositor doesn't send one (DEFAULT_REPEAT).
    pub const REPEAT_DELAY: Duration = Duration::from_millis(600);

    /// Backspace repeat rate when the compositor doesn't send one (DEFAULT_REPEAT).
    pub const REPEAT_INTERVAL: Duration = Duration::from_millis(40);
}

/// Unitless multiples.
pub mod scale {
    /// The share of the window's height above the keypad (DISPLAY_SHARE).
    pub const DISPLAY_SHARE: f32 = 0.3;

    /// Operator and = labels against KEY_SIZE.
    pub const OPERATOR_SCALE: f32 = 1.3;

    /// The most of a key's height its label may take.
    pub const LABEL_CAP: f32 = 0.5;

    /// key: how far background moves towards foreground on a dark theme (0.06 light, key-mix-light).
    pub const KEY_MIX_DARK: f32 = 0.08;

    /// key on a light theme.
    pub const KEY_MIX_LIGHT: f32 = 0.06;

    /// key-held on a dark theme (0.14 light).
    pub const KEY_HELD_MIX_DARK: f32 = 0.18;

    /// key-held on a light theme.
    pub const KEY_HELD_MIX_LIGHT: f32 = 0.14;

    /// muted: how far background moves towards foreground before readable().
    pub const MUTED_MIX: f32 = 0.65;

    /// accent-held: how far accent moves away from its label.
    pub const ACCENT_HELD_MIX: f32 = 0.25;

    /// The smallest text-size factor followed (src/textsize.rs).
    pub const TEXT_SCALE_MIN: f32 = 0.75;

    /// The largest text-size factor followed: WCAG 1.4.4's 200%.
    pub const TEXT_SCALE_MAX: f32 = 2.0;
}
