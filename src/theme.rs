//! UI colour tokens. The dark palette is a warm gray: chrome steps up
//! in brightness from window (#1a1a18) → panels (#1e1e1c) → editor (#262624), with a soft orange
//! accent. A matching light palette is used when the syntax theme is light.

use gpui::{Hsla, Rgba, hsla, rgb};

pub type Col = Hsla;

#[derive(Clone)]
#[allow(dead_code)]
pub struct Theme {
    pub dark: bool,
    /// Title bar, activity strip, status bar, gaps between cards.
    pub window: Col,
    /// Sidebar, panels, tab bars.
    pub side: Col,
    /// Editor surface, active tabs, quick-input.
    pub bg: Col,
    pub panel: Col,
    /// Outline of the main cards (editor/terminal panes, navigator panel):
    /// a darker, quieter line than the generic `border` used by controls.
    pub panel_border: Col,
    pub input: Col,
    pub line_hl: Col,
    pub hover: Col,
    pub list_sel: Col,
    pub border: Col,
    pub border_strong: Col,
    /// Headings, active tab text.
    pub text: Col,
    /// Tree rows, body copy.
    pub text_ui: Col,
    pub dim: Col,
    pub faint: Col,
    pub fainter: Col,
    pub lnum: Col,
    pub lnum_active: Col,
    pub accent: Col,
    pub cursor: Col,
    pub selection: Col,
    pub word_hl: Col,
    pub find_match: Col,
    pub find_current: Col,
    pub flash: Col,
    pub indent_guide: Col,
    pub indent_guide_active: Col,
    pub link: Col,
    pub green: Col,
    pub red: Col,
    pub yellow: Col,
    pub cyan: Col,
    pub magenta: Col,
    pub blue: Col,
    pub orange: Col,
    pub add_bg: Col,
    pub add_word: Col,
    pub add_gut: Col,
    pub del_bg: Col,
    pub del_word: Col,
    pub del_gut: Col,
    pub git_modified: Col,
    pub git_added: Col,
    pub git_deleted: Col,
    pub brackets: [Col; 3],
    pub badge_bg: Col,
    pub badge_fg: Col,
    pub shadow: Col,
}

pub fn hex(v: u32) -> Col {
    Hsla::from(rgb(v))
}

pub fn alpha(c: Col, a: u8) -> Col {
    Hsla { a: a as f32 / 255.0, ..c }
}

/// egui's `gamma_multiply`: scale the alpha channel, keep the hue.
pub fn mul_alpha(c: Col, f: f32) -> Col {
    c.opacity(f)
}

impl Theme {
    pub fn warm_dark() -> Theme {
        let accent = hex(0xe58a67);
        let green = hex(0x8fc49d);
        let red = hex(0xe5675f);
        Theme {
            dark: true,
            window: hex(0x1a1a18),
            side: hex(0x1e1e1c),
            bg: hex(0x262624),
            panel: hex(0x1e1e1c),
            panel_border: hex(0x2b2b29),
            input: hex(0x2a2a28),
            line_hl: hex(0x2e2e2c),
            hover: hex(0x2a2a28),
            list_sel: hex(0x333331),
            border: hex(0x383836),
            border_strong: hex(0x444442),
            text: hex(0xe8e4dd),
            text_ui: hex(0xc0bcb1),
            dim: hex(0x8a8a88),
            faint: hex(0x6a6a68),
            fainter: hex(0x5a5a58),
            lnum: hex(0x4a4a48),
            lnum_active: hex(0x8a8a88),
            accent,
            cursor: accent,
            selection: alpha(hex(0x8a6a58), 110),
            word_hl: hex(0x3a3936),
            find_match: alpha(hex(0xe2c686), 55),
            find_current: alpha(accent, 140),
            flash: alpha(accent, 40),
            indent_guide: hex(0x323230),
            indent_guide_active: hex(0x4a4a48),
            link: hex(0xaac7ec),
            green,
            red,
            yellow: hex(0xe2c686),
            cyan: hex(0x7fc4c4),
            magenta: hex(0xcc76d1),
            blue: hex(0xaac7ec),
            orange: accent,
            add_bg: hex(0x263028),
            add_word: hex(0x35503b),
            add_gut: hex(0x2b3a2e),
            del_bg: hex(0x352423),
            del_word: hex(0x5a302c),
            del_gut: hex(0x422b29),
            git_modified: hex(0xe2c08d),
            git_added: hex(0x8fc49d),
            git_deleted: hex(0xe5675f),
            brackets: [hex(0xf9d949), hex(0xcc76d1), hex(0x6fb3f0)],
            badge_bg: accent,
            badge_fg: hex(0x1a1a18),
            shadow: alpha(hsla(0.0, 0.0, 0.0, 1.0), 110),
        }
    }

    pub fn warm_light() -> Theme {
        let accent = hex(0xc2603c);
        Theme {
            dark: false,
            window: hex(0xebe8e1),
            side: hex(0xf3f1ec),
            bg: hex(0xfbfaf7),
            panel: hex(0xf3f1ec),
            panel_border: hex(0xcac3b3),
            input: hex(0xffffff),
            line_hl: hex(0xf1eee7),
            hover: hex(0xe9e6df),
            list_sel: hex(0xe1ddd4),
            border: hex(0xdcd8cf),
            border_strong: hex(0xcfcac0),
            text: hex(0x2b2a27),
            text_ui: hex(0x45433e),
            dim: hex(0x6f6c65),
            faint: hex(0x8d8a83),
            fainter: hex(0xa29f98),
            lnum: hex(0xb5b2aa),
            lnum_active: hex(0x55534d),
            accent,
            cursor: accent,
            selection: alpha(hex(0xe8b9a3), 150),
            word_hl: hex(0xe8e4dc),
            find_match: alpha(hex(0xf0c75e), 110),
            find_current: alpha(accent, 120),
            flash: alpha(accent, 40),
            indent_guide: hex(0xe6e2da),
            indent_guide_active: hex(0xc9c4ba),
            link: hex(0x2f6fb5),
            green: hex(0x3d8a55),
            red: hex(0xc4423a),
            yellow: hex(0x9a6a00),
            cyan: hex(0x1b7c83),
            magenta: hex(0x8f4fa0),
            blue: hex(0x2f6fb5),
            orange: accent,
            add_bg: hex(0xe7f4e9),
            add_word: hex(0xbfe3c6),
            add_gut: hex(0xd5ecda),
            del_bg: hex(0xfbe9e7),
            del_word: hex(0xf3c4be),
            del_gut: hex(0xf5d6d2),
            git_modified: hex(0x9a6a00),
            git_added: hex(0x3d8a55),
            git_deleted: hex(0xc4423a),
            brackets: [hex(0xb08800), hex(0x9c4fb0), hex(0x2f6fb5)],
            badge_bg: accent,
            badge_fg: hex(0xffffff),
            shadow: alpha(hsla(0.0, 0.0, 0.0, 1.0), 40),
        }
    }

    /// Pick the palette that suits the syntax theme's background.
    pub fn for_background(bg: Option<Col>) -> Theme {
        let lum = bg.map(|c| {
            let r: Rgba = c.into();
            (0.299 * r.r + 0.587 * r.g + 0.114 * r.b) * 255.0
        }).unwrap_or(0.0);
        if lum < 128.0 { Theme::warm_dark() } else { Theme::warm_light() }
    }

    /// Origin colour of the window frame gradient (the exposed background
    /// around the cards) for a randomised hue in degrees. Kept very close
    /// to the window tone in lightness and saturation, so any hue reads
    /// as a faint glassy sheen at the corner rather than a coloured panel;
    /// the gradient fades to `window` within a short distance.
    pub fn frame_gradient_from(&self, hue_deg: f32) -> Col {
        let h = (hue_deg.rem_euclid(360.0)) / 360.0;
        if self.dark {
            hsla(h, 0.14, 0.13, 1.0)
        } else {
            hsla(h, 0.20, 0.95, 1.0)
        }
    }

    pub fn status(&self, s: char) -> Col {
        match s {
            'A' | 'U' => self.git_added,
            'D' => self.git_deleted,
            'M' | 'T' => self.git_modified,
            'R' | 'C' => self.cyan,
            _ => self.magenta,
        }
    }
}
