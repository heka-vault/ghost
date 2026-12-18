//! Re-export OCR perception bound to `capture::Frame`.

pub use ghost_desktop_platform::perception::{
    FrameSource, Line, MAX_CONTROLS, Rect, Word, controls, masks, protect, scale_for, strip,
    strip_at, warm,
};

pub type Index = ghost_desktop_platform::perception::Index<super::capture::Frame>;
