//! Built-in AstraOS pointer cursor shapes and pre-rasterized ARGB8888 sprites.
//!
//! Every sprite is compiled at build time from `crates/astra-ui/assets/cursors/*.svg`
//! at both 1× (`32×32`) and 2× (`64×64`) scales in premultiplied little-endian ARGB8888
//! (`[B, G, R, A]`), matching Wayland SHM and Smithay `Fourcc::Argb8888` directly.

const LOGICAL_SIZE: i32 = 32;
const PLANE_1X_BYTES: usize = (LOGICAL_SIZE as usize) * (LOGICAL_SIZE as usize) * 4;
const PLANE_2X_BYTES: usize = (LOGICAL_SIZE as usize * 2) * (LOGICAL_SIZE as usize * 2) * 4;

macro_rules! cursor_sprite {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/cursor-", $name, ".argb"))
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorShape {
    #[default]
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    Move,
    EwResize,
    NsResize,
    NwseResize,
    NeswResize,
    Crosshair,
    NotAllowed,
    Progress,
    Wait,
    Copy,
    Help,
    ContextMenu,
}

#[derive(Clone, Copy, Debug)]
pub struct CursorSprite {
    /// Premultiplied little-endian `Argb8888` pixel data (`[B, G, R, A]`).
    pub pixels: &'static [u8],
    /// Physical buffer width in pixels (`32` at 1×, `64` at 2×).
    pub width: i32,
    /// Physical buffer height in pixels (`32` at 1×, `64` at 2×).
    pub height: i32,
    /// Buffer scale factor (`1` or `2`).
    pub scale: i32,
    /// Pointer hotspot `(x, y)` in logical pixels within the `32×32` frame.
    pub hotspot: (i32, i32),
}

impl CursorShape {
    pub const ALL: &'static [Self] = &[
        Self::Default,
        Self::Pointer,
        Self::Text,
        Self::Grab,
        Self::Grabbing,
        Self::Move,
        Self::EwResize,
        Self::NsResize,
        Self::NwseResize,
        Self::NeswResize,
        Self::Crosshair,
        Self::NotAllowed,
        Self::Progress,
        Self::Wait,
        Self::Copy,
        Self::Help,
        Self::ContextMenu,
    ];

    pub const fn logical_size(self) -> (i32, i32) {
        (LOGICAL_SIZE, LOGICAL_SIZE)
    }

    /// Logical hotspot `(x, y)` matching the SVG viewBox coordinates.
    pub const fn hotspot(self) -> (i32, i32) {
        match self {
            Self::Default | Self::Progress | Self::Copy | Self::Help | Self::ContextMenu => (6, 4),
            Self::Pointer => (12, 4),
            Self::Grab => (16, 15),
            Self::Text
            | Self::Grabbing
            | Self::Move
            | Self::EwResize
            | Self::NsResize
            | Self::NwseResize
            | Self::NeswResize
            | Self::Crosshair
            | Self::NotAllowed
            | Self::Wait => (16, 16),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Pointer => "pointer",
            Self::Text => "text",
            Self::Grab => "grab",
            Self::Grabbing => "grabbing",
            Self::Move => "move",
            Self::EwResize => "ew-resize",
            Self::NsResize => "ns-resize",
            Self::NwseResize => "nwse-resize",
            Self::NeswResize => "nesw-resize",
            Self::Crosshair => "crosshair",
            Self::NotAllowed => "not-allowed",
            Self::Progress => "progress",
            Self::Wait => "wait",
            Self::Copy => "copy",
            Self::Help => "help",
            Self::ContextMenu => "context-menu",
        }
    }

    /// Maps CSS / XCursor / `wp_cursor_shape_v1` cursor names into an AstraOS shape.
    pub fn from_name(name: &str) -> Self {
        match name {
            "pointer" | "hand" | "hand1" | "hand2" | "pointing_hand" => Self::Pointer,
            "text" | "xterm" | "ibeam" | "vertical-text" => Self::Text,
            "grab" | "openhand" => Self::Grab,
            "grabbing" | "closedhand" | "dnd-move" => Self::Grabbing,
            "move" | "fleur" | "all-scroll" | "all-resize" | "size_all" => Self::Move,
            "ew-resize" | "e-resize" | "w-resize" | "col-resize" | "sb_h_double_arrow"
            | "size_hor" | "left_side" | "right_side" | "split_h" => Self::EwResize,
            "ns-resize" | "n-resize" | "s-resize" | "row-resize" | "sb_v_double_arrow"
            | "size_ver" | "top_side" | "bottom_side" | "split_v" => Self::NsResize,
            "nwse-resize"
            | "nw-resize"
            | "se-resize"
            | "bd_double_arrow"
            | "size_fdiag"
            | "top_left_corner"
            | "bottom_right_corner" => Self::NwseResize,
            "nesw-resize" | "ne-resize" | "sw-resize" | "fd_double_arrow" | "size_bdiag"
            | "top_right_corner" | "bottom_left_corner" => Self::NeswResize,
            "crosshair" | "cross" | "cell" | "tcross" => Self::Crosshair,
            "not-allowed" | "no-drop" | "crossed_circle" | "forbidden" | "dnd-no-drop" => {
                Self::NotAllowed
            }
            "progress" | "left_ptr_watch" | "half-busy" => Self::Progress,
            "wait" | "watch" => Self::Wait,
            "copy" | "dnd-copy" | "alias" | "dnd-link" | "dnd-ask" => Self::Copy,
            "help" | "question_arrow" | "whats_this" => Self::Help,
            "context-menu" => Self::ContextMenu,
            _ => Self::Default,
        }
    }

    /// Returns the pre-rasterized ARGB8888 sprite for the requested output scale (`1` or `2`).
    pub fn sprite(self, scale: i32) -> CursorSprite {
        let data: &'static [u8] = match self {
            Self::Default => cursor_sprite!("default"),
            Self::Pointer => cursor_sprite!("pointer"),
            Self::Text => cursor_sprite!("text"),
            Self::Grab => cursor_sprite!("grab"),
            Self::Grabbing => cursor_sprite!("grabbing"),
            Self::Move => cursor_sprite!("move"),
            Self::EwResize => cursor_sprite!("ew-resize"),
            Self::NsResize => cursor_sprite!("ns-resize"),
            Self::NwseResize => cursor_sprite!("nwse-resize"),
            Self::NeswResize => cursor_sprite!("nesw-resize"),
            Self::Crosshair => cursor_sprite!("crosshair"),
            Self::NotAllowed => cursor_sprite!("not-allowed"),
            Self::Progress => cursor_sprite!("progress"),
            Self::Wait => cursor_sprite!("wait"),
            Self::Copy => cursor_sprite!("copy"),
            Self::Help => cursor_sprite!("help"),
            Self::ContextMenu => cursor_sprite!("context-menu"),
        };
        if scale >= 2 {
            CursorSprite {
                pixels: &data[PLANE_1X_BYTES..PLANE_1X_BYTES + PLANE_2X_BYTES],
                width: LOGICAL_SIZE * 2,
                height: LOGICAL_SIZE * 2,
                scale: 2,
                hotspot: self.hotspot(),
            }
        } else {
            CursorSprite {
                pixels: &data[..PLANE_1X_BYTES],
                width: LOGICAL_SIZE,
                height: LOGICAL_SIZE,
                scale: 1,
                hotspot: self.hotspot(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_cursor_sprites_render_with_valid_hotspots_and_contrast_at_1x_and_2x() {
        for &shape in CursorShape::ALL {
            let (hx, hy) = shape.hotspot();
            assert!(
                (0..LOGICAL_SIZE).contains(&hx),
                "{shape:?} hotspot x out of range"
            );
            assert!(
                (0..LOGICAL_SIZE).contains(&hy),
                "{shape:?} hotspot y out of range"
            );
            assert_eq!(CursorShape::from_name(shape.name()), shape);

            for scale in [1, 2] {
                let sprite = shape.sprite(scale);
                assert_eq!(sprite.scale, scale);
                assert_eq!(sprite.width, LOGICAL_SIZE * scale);
                assert_eq!(sprite.height, LOGICAL_SIZE * scale);
                assert_eq!(
                    sprite.pixels.len(),
                    (sprite.width as usize) * (sprite.height as usize) * 4
                );

                // Every cursor must have opaque body/accent, crisp bright outline, and soft drop shadow.
                let mut opaque = 0usize;
                let mut bright = 0usize;
                let mut shadow = 0usize;
                for &[b, g, r, a] in sprite.pixels.as_chunks::<4>().0 {
                    if a >= 200 {
                        opaque += 1;
                        if r >= 220 && g >= 220 && b >= 220 {
                            bright += 1;
                        }
                    } else if (12..140).contains(&a) {
                        shadow += 1;
                    }
                }
                assert!(
                    opaque >= (25 * scale * scale) as usize,
                    "{shape:?}@{scale}x has too few opaque pixels: {opaque}"
                );
                assert!(
                    bright >= (8 * scale * scale) as usize,
                    "{shape:?}@{scale}x lacks crisp bright contrast rim: {bright}"
                );
                assert!(
                    shadow >= (20 * scale * scale) as usize,
                    "{shape:?}@{scale}x lacks soft drop shadow: {shadow}"
                );
            }
        }
    }

    #[test]
    fn xcursor_and_css_aliases_map_to_expected_shapes() {
        assert_eq!(CursorShape::from_name("left_ptr"), CursorShape::Default);
        assert_eq!(CursorShape::from_name("hand2"), CursorShape::Pointer);
        assert_eq!(CursorShape::from_name("xterm"), CursorShape::Text);
        assert_eq!(
            CursorShape::from_name("sb_h_double_arrow"),
            CursorShape::EwResize
        );
        assert_eq!(
            CursorShape::from_name("bd_double_arrow"),
            CursorShape::NwseResize
        );
        assert_eq!(
            CursorShape::from_name("left_ptr_watch"),
            CursorShape::Progress
        );
        assert_eq!(
            CursorShape::from_name("crossed_circle"),
            CursorShape::NotAllowed
        );
    }
}
