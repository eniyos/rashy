//! Windows has no continuous stream backend yet; captures keep using the one-shot GDI path.
use super::{on_stream_failed, Bounds};

pub(super) struct ActiveStream;

impl ActiveStream {
    pub(super) fn stop(self) {}
}

pub(super) fn supported() -> bool {
    false
}

pub(super) fn screen_recording_available() -> bool {
    false
}

pub(super) fn main_display_bounds() -> Option<Bounds> {
    None
}

pub(super) fn start(generation: u64, _width: u32, _height: u32, _fps: u32) {
    on_stream_failed(
        generation,
        "continuous screen stream is not implemented on Windows".to_string(),
    );
}
