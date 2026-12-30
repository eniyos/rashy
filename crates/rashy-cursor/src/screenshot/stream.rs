//! Continuous screen stream (newest-frame cache).
//!
//! A screen-capture stream runs on the main display at up to 1920×1080, 20 fps while captures
//! are happening (on macOS via ScreenCaptureKit `SCStream`). The newest complete frame (BGRA,
//! top-down) sits behind a mutex with the arrival time of its latest confirmation: a complete
//! frame, or an idle callback telling us nothing changed since the last frame. Captures whose
//! region lies inside the streamed display and whose frame was confirmed within
//! [`FRESHNESS_MS`] are served by cropping and resampling that frame (no capture round trip);
//! everything else falls back to the existing one-shot capture unchanged.
//!
//! The stream starts lazily on the first capture request (or explicitly via [`start_stream`]),
//! stops itself after [`IDLE_TIMEOUT`] without a capture request, and marks itself
//! [`ScreenStreamState::Unavailable`] after a permission or start failure so later captures go
//! straight to the one-shot path without retrying or blocking.
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[path = "stream/macos.rs"]
mod backend;
#[cfg(windows)]
#[path = "stream/windows.rs"]
mod backend;

use super::fit_dimensions;

pub(crate) type Bounds = (i32, i32, i32, i32);

/// A cached frame may be served for this long after it was last confirmed (complete frame or
/// an idle callback saying the screen still shows that frame).
pub(crate) const FRESHNESS_MS: u64 = 150;
/// Stop the stream after this long without a capture request.
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_POLL: Duration = Duration::from_millis(200);
/// 20 fps (50 ms minimum frame interval) keeps CPU and memory bandwidth low while staying well
/// inside the 150 ms freshness window.
pub(crate) const STREAM_FPS: u32 = 20;
/// `ScreenResolution::P720` tops out at 1280×720, but window and region captures are cropped
/// from the cached display frame at logical point resolution, so keep up to 1920×1080 points
/// (8.3 MB per frame) to avoid blurring small Retina windows while bounding memory and copy cost.
pub(crate) const STREAM_MAX_W: u32 = 1920;
pub(crate) const STREAM_MAX_H: u32 = 1080;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenStreamState {
    Stopped,
    Starting,
    Running,
    Unavailable,
}

/// Lightweight counters for tracing how captures were served.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenStreamStats {
    pub state: ScreenStreamState,
    pub frames_delivered: u64,
    pub idle_callbacks: u64,
    pub frames_out_of_order: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    /// Age of the newest frame's last confirmation, in ms (`None` before the first frame).
    pub latest_frame_age_ms: Option<u64>,
    pub stream_width: Option<u32>,
    pub stream_height: Option<u32>,
    pub unavailable_reason: Option<String>,
}

impl ScreenStreamStats {
    pub fn latest_frame_is_fresh(&self) -> Option<bool> {
        self.latest_frame_age_ms
            .map(|ms| frame_is_fresh(Duration::from_millis(ms)))
    }
}

struct LatestFrame {
    /// Tightly packed top-down BGRA pixels of the whole streamed display.
    bgra: Vec<u8>,
    width: u32,
    height: u32,
    /// Global display bounds in points `(left, top, right, bottom)`.
    display: Bounds,
    /// Arrival of the newest complete frame, refreshed by idle callbacks.
    confirmed_at: Instant,
    pts_ns: u64,
    seq: u64,
}

struct FrameCache {
    latest: Option<LatestFrame>,
    spare: Vec<u8>,
    delivered: u64,
    idle_confirms: u64,
    out_of_order: u64,
}

impl FrameCache {
    fn new() -> Self {
        Self { latest: None, spare: Vec::new(), delivered: 0, idle_confirms: 0, out_of_order: 0 }
    }

    fn clear(&mut self) {
        self.latest = None;
        self.spare = Vec::new();
    }

    fn publish(
        &mut self,
        now: Instant,
        display: Bounds,
        width: u32,
        height: u32,
        pts_ns: u64,
        fill: impl FnOnce(&mut [u8]),
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let prev_pts = self.latest.as_ref().map(|frame| frame.pts_ns);
        if !should_replace_latest(prev_pts, pts_ns) {
            self.out_of_order += 1;
            return;
        }
        let len = width as usize * height as usize * 4;
        let mut buf = std::mem::take(&mut self.spare);
        if buf.len() != len {
            buf.clear();
            buf.resize(len, 0);
        }
        fill(&mut buf);
        if self.latest.is_some() {
            let prev = self.latest.as_mut().expect("checked above");
            std::mem::swap(&mut prev.bgra, &mut buf);
            prev.width = width;
            prev.height = height;
            prev.display = display;
            prev.confirmed_at = now;
            prev.pts_ns = pts_ns;
            prev.seq = prev.seq.wrapping_add(1);
            self.spare = buf;
        } else {
            self.latest = Some(LatestFrame {
                bgra: buf,
                width,
                height,
                display,
                confirmed_at: now,
                pts_ns,
                seq: 1,
            });
        }
        self.delivered = self.delivered.wrapping_add(1);
    }

    /// An idle callback means the screen still shows the last complete frame.
    fn confirm(&mut self, now: Instant) {
        self.idle_confirms = self.idle_confirms.wrapping_add(1);
        if let Some(frame) = self.latest.as_mut() {
            frame.confirmed_at = now;
        }
    }

    fn age(&self, now: Instant) -> Option<Duration> {
        self.latest
            .as_ref()
            .map(|frame| now.saturating_duration_since(frame.confirmed_at))
    }
}

struct Inner {
    state: ScreenStreamState,
    generation: u64,
    backend: Option<backend::ActiveStream>,
    cache: FrameCache,
    last_request_at: Instant,
    stream_display: Option<Bounds>,
    stream_size: Option<(u32, u32)>,
    cache_hits: u64,
    cache_misses: u64,
    unavailable_reason: Option<String>,
}

impl Inner {
    fn new() -> Self {
        Self {
            state: ScreenStreamState::Stopped,
            generation: 0,
            backend: None,
            cache: FrameCache::new(),
            last_request_at: Instant::now(),
            stream_display: None,
            stream_size: None,
            cache_hits: 0,
            cache_misses: 0,
            unavailable_reason: None,
        }
    }
}

fn shared() -> &'static Mutex<Inner> {
    static STREAM: OnceLock<Mutex<Inner>> = OnceLock::new();
    STREAM.get_or_init(|| Mutex::new(Inner::new()))
}

pub fn stream_state() -> ScreenStreamState {
    shared().lock().state
}

pub fn latest_frame_age_ms() -> Option<u64> {
    let now = Instant::now();
    shared()
        .lock()
        .cache
        .age(now)
        .map(|age| age.as_millis() as u64)
}

pub fn frames_delivered() -> u64 {
    shared().lock().cache.delivered
}

pub fn stream_stats() -> ScreenStreamStats {
    let now = Instant::now();
    let inner = shared().lock();
    let (stream_width, stream_height) = match inner.stream_size {
        Some((w, h)) => (Some(w), Some(h)),
        None => (None, None),
    };
    ScreenStreamStats {
        state: inner.state,
        frames_delivered: inner.cache.delivered,
        idle_callbacks: inner.cache.idle_confirms,
        frames_out_of_order: inner.cache.out_of_order,
        cache_hits: inner.cache_hits,
        cache_misses: inner.cache_misses,
        latest_frame_age_ms: inner.cache.age(now).map(|age| age.as_millis() as u64),
        stream_width,
        stream_height,
        unavailable_reason: inner.unavailable_reason.clone(),
    }
}

/// Starts streaming the main display asynchronously (returns immediately). Also clears a prior
/// `Unavailable` state so an explicit retry is possible.
pub fn start_stream() -> Result<()> {
    start_stream_internal(true)
}

/// Stops the stream (if any) and clears the cached frame; the next capture lazily starts again.
pub fn stop_stream() {
    stop_stream_internal();
}

/// Returns a BGRA frame for `region` from the newest streamed frame when it is usable; `None`
/// tells the caller to take the regular one-shot capture path.
pub(crate) fn try_cached_bgra(region: Bounds, out_w: u32, out_h: u32) -> Option<Vec<u8>> {
    let now = Instant::now();
    let main_display = backend::main_display_bounds();
    let start_now = {
        let mut inner = shared().lock();
        let hit = inner.cache.latest.as_ref().and_then(|frame| {
            let age = now.saturating_duration_since(frame.confirmed_at);
            can_serve(inner.state, age, frame.display, region, out_w, out_h)
                .then(|| composite_bgra(frame, region, out_w, out_h))
        });
        if let Some(bgra) = hit {
            inner.cache_hits = inner.cache_hits.wrapping_add(1);
            inner.last_request_at = now;
            return Some(bgra);
        }
        inner.cache_misses = inner.cache_misses.wrapping_add(1);
        inner.last_request_at = now;
        let region_on_main =
            main_display.is_some_and(|display| region_inside_display(display, region));
        should_lazy_start(inner.state, inner.unavailable_reason.is_some(), region_on_main)
    };
    if start_now {
        let _ = start_stream_internal(false);
    }
    None
}

fn start_stream_internal(explicit: bool) -> Result<()> {
    let (generation, width, height) = {
        let mut inner = shared().lock();
        match inner.state {
            ScreenStreamState::Running | ScreenStreamState::Starting => return Ok(()),
            ScreenStreamState::Unavailable if !explicit => {
                return Err(anyhow!(
                    "{}",
                    inner
                        .unavailable_reason
                        .clone()
                        .unwrap_or_else(|| "screen stream unavailable".to_string())
                ));
            }
            _ => {}
        }
        if explicit {
            inner.unavailable_reason = None;
        }
        if !backend::supported() {
            return mark_unavailable(&mut inner, "continuous screen stream is not supported here");
        }
        if !backend::screen_recording_available() {
            return mark_unavailable(&mut inner, "Screen Recording permission is off");
        }
        let Some(display) = backend::main_display_bounds() else {
            return mark_unavailable(&mut inner, "no main display to stream");
        };
        let display_w = (display.2 - display.0).max(0) as u32;
        let display_h = (display.3 - display.1).max(0) as u32;
        if display_w == 0 || display_h == 0 {
            return mark_unavailable(&mut inner, "main display has zero size");
        }
        let (width, height) = stream_target_size(display_w, display_h);
        inner.generation = inner.generation.wrapping_add(1);
        inner.state = ScreenStreamState::Starting;
        inner.stream_display = Some(display);
        inner.stream_size = Some((width, height));
        inner.cache.clear();
        inner.last_request_at = Instant::now();
        (inner.generation, width, height)
    };
    if !spawn_idle_monitor(generation) {
        on_stream_failed(generation, "could not start the stream idle monitor".to_string());
        return Err(anyhow!("could not start the stream idle monitor"));
    }
    backend::start(generation, width, height, STREAM_FPS);
    Ok(())
}

fn mark_unavailable(inner: &mut Inner, reason: &str) -> Result<()> {
    inner.state = ScreenStreamState::Unavailable;
    inner.unavailable_reason = Some(reason.to_string());
    inner.cache.clear();
    inner.stream_display = None;
    inner.stream_size = None;
    tracing::warn!("rashy screen stream unavailable: {reason}");
    Err(anyhow!(reason.to_string()))
}

fn stop_stream_internal() {
    let backend = {
        let mut inner = shared().lock();
        inner.generation = inner.generation.wrapping_add(1);
        inner.state = ScreenStreamState::Stopped;
        inner.unavailable_reason = None;
        inner.cache.clear();
        inner.stream_display = None;
        inner.stream_size = None;
        inner.backend.take()
    };
    if let Some(active) = backend {
        active.stop();
    }
}

fn spawn_idle_monitor(generation: u64) -> bool {
    std::thread::Builder::new()
        .name("rashy-stream-idle".to_string())
        .spawn(move || loop {
            std::thread::sleep(IDLE_POLL);
            let now = Instant::now();
            let stop_now = {
                let inner = shared().lock();
                if monitor_should_exit(inner.state, inner.generation, generation) {
                    return;
                }
                idle_timed_out(now.saturating_duration_since(inner.last_request_at))
            };
            if stop_now {
                stop_stream_internal();
                return;
            }
        })
        .is_ok()
}

fn on_stream_started(generation: u64, active: backend::ActiveStream) {
    let rejected = {
        let mut inner = shared().lock();
        if inner.generation == generation && inner.state == ScreenStreamState::Starting {
            inner.backend = Some(active);
            inner.state = ScreenStreamState::Running;
            None
        } else {
            Some(active)
        }
    };
    if let Some(active) = rejected {
        active.stop();
    }
}

fn on_stream_failed(generation: u64, reason: String) {
    let stale = {
        let mut inner = shared().lock();
        if inner.generation != generation || inner.state == ScreenStreamState::Unavailable {
            return;
        }
        let stale = inner.backend.take();
        inner.state = ScreenStreamState::Unavailable;
        inner.unavailable_reason = Some(reason.clone());
        inner.cache.clear();
        inner.stream_display = None;
        inner.stream_size = None;
        tracing::warn!("rashy screen stream unavailable: {reason}");
        stale
    };
    if let Some(active) = stale {
        active.stop();
    }
}

/// The stream stopped on its own (delegate error): fall back to one-shot captures until restarted.
fn on_stream_stopped(generation: u64, reason: String) {
    let mut inner = shared().lock();
    if inner.generation != generation || inner.state != ScreenStreamState::Running {
        return;
    }
    inner.backend = None;
    inner.state = ScreenStreamState::Unavailable;
    inner.unavailable_reason = Some(reason.clone());
    inner.cache.clear();
    inner.stream_display = None;
    inner.stream_size = None;
    tracing::warn!("rashy screen stream stopped: {reason}");
}

fn is_starting(generation: u64) -> bool {
    let inner = shared().lock();
    inner.generation == generation && inner.state == ScreenStreamState::Starting
}

/// Publishes a complete frame from the stream callback. `fill` writes tightly packed BGRA
/// pixels (width * height * 4 bytes); it is not called if the stream was stopped meanwhile.
#[cfg(target_os = "macos")]
fn publish_frame(
    generation: u64,
    width: u32,
    height: u32,
    pts_ns: u64,
    fill: impl FnOnce(&mut [u8]),
) {
    let now = Instant::now();
    let mut inner = shared().lock();
    if inner.generation != generation || inner.state != ScreenStreamState::Running {
        return;
    }
    let Some(display) = inner.stream_display else {
        return;
    };
    inner.cache.publish(now, display, width, height, pts_ns, fill);
}

/// An idle callback confirms the cached frame is still what is on screen.
#[cfg(target_os = "macos")]
fn confirm_latest(generation: u64) {
    let now = Instant::now();
    let mut inner = shared().lock();
    if inner.generation != generation || inner.state != ScreenStreamState::Running {
        return;
    }
    inner.cache.confirm(now);
}

fn frame_is_fresh(age: Duration) -> bool {
    age <= Duration::from_millis(FRESHNESS_MS)
}

fn idle_timed_out(elapsed_since_request: Duration) -> bool {
    elapsed_since_request >= IDLE_TIMEOUT
}

fn region_inside_display(display: Bounds, region: Bounds) -> bool {
    let (rl, rt, rw, rh) = region;
    rw > 0
        && rh > 0
        && rl >= display.0
        && rt >= display.1
        && rl + rw <= display.2
        && rt + rh <= display.3
}

fn can_serve(
    state: ScreenStreamState,
    frame_age: Duration,
    frame_display: Bounds,
    region: Bounds,
    out_w: u32,
    out_h: u32,
) -> bool {
    state == ScreenStreamState::Running
        && out_w > 0
        && out_h > 0
        && frame_is_fresh(frame_age)
        && region_inside_display(frame_display, region)
}

fn should_lazy_start(state: ScreenStreamState, has_failure: bool, region_on_main: bool) -> bool {
    state == ScreenStreamState::Stopped && !has_failure && region_on_main
}

fn monitor_should_exit(state: ScreenStreamState, current_gen: u64, expected_gen: u64) -> bool {
    current_gen != expected_gen || matches!(state, ScreenStreamState::Stopped | ScreenStreamState::Unavailable)
}

fn should_replace_latest(prev_pts_ns: Option<u64>, new_pts_ns: u64) -> bool {
    match prev_pts_ns {
        None => true,
        Some(_) if new_pts_ns == 0 => true,
        Some(0) => true,
        Some(prev) => new_pts_ns >= prev,
    }
}

fn stream_target_size(display_w: u32, display_h: u32) -> (u32, u32) {
    fit_dimensions(display_w, display_h, STREAM_MAX_W, STREAM_MAX_H)
}

/// Pixel crop `(x, y, w, h)` inside the frame for a global point region, when it lies inside the
/// streamed display.
fn source_crop_px(
    display: Bounds,
    frame_w: u32,
    frame_h: u32,
    region: Bounds,
) -> Option<(u32, u32, u32, u32)> {
    if frame_w == 0 || frame_h == 0 || !region_inside_display(display, region) {
        return None;
    }
    let (dl, dt, dr, db) = display;
    let (dw, dh) = (dr - dl, db - dt);
    if dw <= 0 || dh <= 0 {
        return None;
    }
    let (rl, rt, rw, rh) = region;
    let sx = frame_w as f64 / dw as f64;
    let sy = frame_h as f64 / dh as f64;
    let scale_axis = |start: i32, len: i32, origin: i32, scale: f64, limit: u32| {
        let a = (((start - origin) as f64) * scale).round().clamp(0.0, limit as f64) as u32;
        let b = (((start - origin + len) as f64) * scale).round().clamp(0.0, limit as f64) as u32;
        if b > a {
            (a, b)
        } else if a < limit {
            (a, a + 1)
        } else {
            (limit - 1, limit)
        }
    };
    let (x0, x1) = scale_axis(rl, rw, dl, sx, frame_w);
    let (y0, y1) = scale_axis(rt, rh, dt, sy, frame_h);
    Some((x0, y0, x1 - x0, y1 - y0))
}

fn axis_spans(out_len: usize, src_len: usize) -> Vec<(usize, usize)> {
    let mut spans = Vec::with_capacity(out_len);
    if out_len == 0 || src_len == 0 {
        return spans;
    }
    if out_len <= src_len {
        for i in 0..out_len {
            let start = i * src_len / out_len;
            let mut end = (i + 1) * src_len / out_len;
            if end <= start {
                end = (start + 1).min(src_len);
            }
            spans.push((start, end));
        }
    } else {
        for i in 0..out_len {
            let nearest = (i * src_len / out_len).min(src_len - 1);
            spans.push((nearest, nearest + 1));
        }
    }
    spans
}

/// Resamples a BGRA crop to `out_w × out_h`: exact copy when sizes match, box average when
/// downscaling, nearest neighbour when upscaling. Alpha is forced opaque.
fn resample_bgra(
    src: &[u8],
    src_w: u32,
    _src_h: u32,
    crop: (u32, u32, u32, u32),
    out_w: u32,
    out_h: u32,
) -> Vec<u8> {
    let (cx, cy, cw, ch) = crop;
    let sw = src_w as usize;
    let (ow, oh) = (out_w as usize, out_h as usize);
    let mut dst = vec![0u8; ow * oh * 4];
    if ow == 0 || oh == 0 || cw == 0 || ch == 0 {
        return dst;
    }
    let stride = sw * 4;
    if ow == cw as usize && oh == ch as usize {
        for y in 0..oh {
            let s0 = (cy as usize + y) * stride + cx as usize * 4;
            let d0 = y * ow * 4;
            dst[d0..d0 + ow * 4].copy_from_slice(&src[s0..s0 + ow * 4]);
            for px in dst[d0..d0 + ow * 4].chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
        return dst;
    }
    let xspans = axis_spans(ow, cw as usize);
    let yspans = axis_spans(oh, ch as usize);
    for y in 0..oh {
        let (sy0, sy1) = yspans[y];
        let drow = y * ow * 4;
        for (x, &(sx0, sx1)) in xspans.iter().enumerate() {
            let mut b = 0u32;
            let mut g = 0u32;
            let mut r = 0u32;
            let count = sx1 - sx0;
            for sy in sy0..sy1 {
                let srow = (cy as usize + sy) * stride + (cx as usize + sx0) * 4;
                for px in src[srow..srow + count * 4].chunks_exact(4) {
                    b += px[0] as u32;
                    g += px[1] as u32;
                    r += px[2] as u32;
                }
            }
            let n = (count * (sy1 - sy0)) as u32;
            let o = drow + x * 4;
            dst[o] = (b / n) as u8;
            dst[o + 1] = (g / n) as u8;
            dst[o + 2] = (r / n) as u8;
            dst[o + 3] = 255;
        }
    }
    dst
}

fn composite_bgra(frame: &LatestFrame, region: Bounds, out_w: u32, out_h: u32) -> Vec<u8> {
    match source_crop_px(frame.display, frame.width, frame.height, region) {
        Some(crop) => resample_bgra(&frame.bgra, frame.width, frame.height, crop, out_w, out_h),
        None => vec![0u8; (out_w * out_h * 4) as usize],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_frame(display: Bounds, width: u32, height: u32, bgra: [u8; 4]) -> LatestFrame {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            pixels.extend_from_slice(&bgra);
        }
        LatestFrame {
            bgra: pixels,
            width,
            height,
            display,
            confirmed_at: Instant::now(),
            pts_ns: 1,
            seq: 1,
        }
    }

    #[test]
    fn freshness_threshold_is_150ms() {
        assert!(frame_is_fresh(Duration::from_millis(0)));
        assert!(frame_is_fresh(Duration::from_millis(149)));
        assert!(frame_is_fresh(Duration::from_millis(150)));
        assert!(!frame_is_fresh(Duration::from_millis(151)));
        assert!(!frame_is_fresh(Duration::from_secs(2)));
    }

    #[test]
    fn idle_auto_stop_after_ten_seconds() {
        assert!(!idle_timed_out(Duration::from_secs(0)));
        assert!(!idle_timed_out(Duration::from_millis(9_999)));
        assert!(idle_timed_out(Duration::from_secs(10)));
        assert!(idle_timed_out(Duration::from_secs(30)));
        assert_eq!(IDLE_TIMEOUT, Duration::from_secs(10));
    }

    #[test]
    fn monitor_exits_when_generation_changes_or_stream_stops() {
        assert!(!monitor_should_exit(ScreenStreamState::Starting, 2, 2));
        assert!(!monitor_should_exit(ScreenStreamState::Running, 2, 2));
        assert!(monitor_should_exit(ScreenStreamState::Stopped, 2, 2));
        assert!(monitor_should_exit(ScreenStreamState::Unavailable, 2, 2));
        assert!(monitor_should_exit(ScreenStreamState::Running, 3, 2));
    }

    #[test]
    fn scope_compatibility_requires_region_inside_streamed_display() {
        let display = (0, 0, 1512, 982);
        assert!(region_inside_display(display, (0, 0, 1512, 982)));
        assert!(region_inside_display(display, (100, 100, 200, 100)));
        assert!(region_inside_display(display, (1412, 882, 100, 100)));
        assert!(!region_inside_display(display, (-1, 0, 100, 100)));
        assert!(!region_inside_display(display, (0, -1, 100, 100)));
        assert!(!region_inside_display(display, (1400, 0, 200, 100)));
        assert!(!region_inside_display(display, (0, 900, 100, 100)));
        assert!(!region_inside_display(display, (10, 10, 0, 50)));
        assert!(region_inside_display((-1000, 0, 0, 800), (-1000, 0, 1000, 800)));
    }

    #[test]
    fn cache_serves_only_running_fresh_frames_covering_the_region() {
        let display = (0, 0, 100, 100);
        let region = (10, 10, 20, 20);
        let fresh = Duration::from_millis(20);
        assert!(can_serve(ScreenStreamState::Running, fresh, display, region, 50, 50));
        assert!(!can_serve(ScreenStreamState::Starting, fresh, display, region, 50, 50));
        assert!(!can_serve(ScreenStreamState::Stopped, fresh, display, region, 50, 50));
        assert!(!can_serve(ScreenStreamState::Unavailable, fresh, display, region, 50, 50));
        assert!(!can_serve(
            ScreenStreamState::Running,
            Duration::from_millis(151),
            display,
            region,
            50,
            50
        ));
        assert!(!can_serve(ScreenStreamState::Running, fresh, display, (90, 90, 20, 20), 50, 50));
        assert!(!can_serve(ScreenStreamState::Running, fresh, display, region, 0, 50));
        assert!(!can_serve(ScreenStreamState::Running, fresh, display, region, 50, 0));
    }

    #[test]
    fn lazy_start_requires_stopped_clean_state_and_region_on_main_display() {
        assert!(should_lazy_start(ScreenStreamState::Stopped, false, true));
        assert!(!should_lazy_start(ScreenStreamState::Stopped, true, true));
        assert!(!should_lazy_start(ScreenStreamState::Stopped, false, false));
        assert!(!should_lazy_start(ScreenStreamState::Starting, false, true));
        assert!(!should_lazy_start(ScreenStreamState::Running, false, true));
        assert!(!should_lazy_start(ScreenStreamState::Unavailable, false, true));
    }

    #[test]
    fn frame_timestamps_must_not_go_backwards() {
        assert!(should_replace_latest(None, 100));
        assert!(should_replace_latest(None, 0));
        assert!(should_replace_latest(Some(100), 101));
        assert!(should_replace_latest(Some(100), 100));
        assert!(!should_replace_latest(Some(100), 99));
        assert!(should_replace_latest(Some(0), 50));
        assert!(should_replace_latest(Some(100), 0));
    }

    #[test]
    fn frame_cache_replaces_newest_frame_and_reuses_buffers() {
        let mut cache = FrameCache::new();
        let display = (0, 0, 4, 4);
        let t0 = Instant::now();
        cache.publish(t0, display, 2, 2, 100, |dst| dst.fill(7));
        assert_eq!(cache.delivered, 1);
        assert_eq!(cache.age(t0 + Duration::from_millis(80)), Some(Duration::from_millis(80)));
        let first_ptr = cache.latest.as_ref().unwrap().bgra.as_ptr();

        let t1 = t0 + Duration::from_millis(50);
        cache.publish(t1, display, 2, 2, 200, |dst| dst.fill(9));
        let latest = cache.latest.as_ref().unwrap();
        assert_eq!(cache.delivered, 2);
        assert_eq!(latest.seq, 2);
        assert_eq!(latest.pts_ns, 200);
        assert!(latest.bgra.iter().all(|&b| b == 9));
        assert_eq!(cache.age(t1 + Duration::from_millis(10)), Some(Duration::from_millis(10)));
        // The old frame buffer became the spare buffer.
        assert_eq!(cache.spare.len(), 16);
        assert_eq!(cache.spare.as_ptr(), first_ptr);
        assert_eq!(cache.out_of_order, 0);
    }

    #[test]
    fn older_pts_never_overwrites_newer_frame() {
        let mut cache = FrameCache::new();
        let display = (0, 0, 4, 4);
        let t0 = Instant::now();
        cache.publish(t0, display, 2, 2, 200, |dst| dst.fill(5));
        cache.publish(t0, display, 2, 2, 150, |dst| dst.fill(99));
        let latest = cache.latest.as_ref().unwrap();
        assert_eq!(latest.pts_ns, 200);
        assert!(latest.bgra.iter().all(|&b| b == 5));
        assert_eq!(cache.delivered, 1);
        assert_eq!(cache.out_of_order, 1);
    }

    #[test]
    fn idle_confirmation_refreshes_freshness_without_new_pixels() {
        let mut cache = FrameCache::new();
        let display = (0, 0, 4, 4);
        let t0 = Instant::now();
        cache.confirm(t0); // before any frame: harmless
        assert_eq!(cache.age(t0), None);
        cache.publish(t0, display, 2, 2, 100, |dst| dst.fill(3));
        let t2 = t0 + Duration::from_secs(2);
        assert!(!frame_is_fresh(cache.age(t2).unwrap()));
        cache.confirm(t2);
        let age = cache.age(t2 + Duration::from_millis(50)).unwrap();
        assert!(frame_is_fresh(age));
        assert_eq!(cache.delivered, 1);
        assert_eq!(cache.idle_confirms, 2);
        cache.clear();
        assert_eq!(cache.age(t2), None);
        assert!(cache.spare.is_empty());
    }

    #[test]
    fn stream_target_size_caps_at_1920x1080_and_keeps_aspect() {
        assert_eq!(stream_target_size(1512, 982), (1512, 982));
        assert_eq!(stream_target_size(1920, 1080), (1920, 1080));
        assert_eq!(stream_target_size(800, 600), (800, 600));
        assert_eq!(stream_target_size(2560, 1440), (1920, 1080));
        assert_eq!(stream_target_size(2560, 1600), (1728, 1080));
        let (w, h) = stream_target_size(3024, 1964);
        assert_eq!(h, 1080);
        assert!(w <= 1920 && w > 1600);
        assert_eq!(stream_target_size(0, 0), (1, 1));
    }

    #[test]
    fn crop_maps_region_points_to_frame_pixels() {
        let display = (0, 0, 100, 100);
        assert_eq!(source_crop_px(display, 100, 100, (10, 20, 30, 40)), Some((10, 20, 30, 40)));
        assert_eq!(source_crop_px(display, 100, 100, (0, 0, 100, 100)), Some((0, 0, 100, 100)));
        let big = (0, 0, 2560, 1440);
        assert_eq!(
            source_crop_px(big, 1920, 1080, (0, 0, 2560, 1440)),
            Some((0, 0, 1920, 1080))
        );
        assert_eq!(
            source_crop_px(big, 1920, 1080, (1000, 500, 400, 300)),
            Some((750, 375, 300, 225))
        );
        assert_eq!(source_crop_px(display, 100, 100, (90, 90, 20, 20)), None);
        assert_eq!(
            source_crop_px((-1920, 0, 0, 1080), 1920, 1080, (-1920, 0, 1920, 1080)),
            Some((0, 0, 1920, 1080))
        );
        // A one-point sliver still maps to at least one pixel row/column.
        let (x, y, w, h) = source_crop_px(display, 10, 10, (99, 99, 1, 1)).unwrap();
        assert!(w >= 1 && h >= 1);
        assert!(x + w <= 10 && y + h <= 10);
    }

    #[test]
    fn resampling_boxes_down_and_copies_identity() {
        // 4×2 image: left half blue=0, right half blue=100.
        let mut src = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                let o = (y * 4 + x) * 4;
                src[o] = if x < 2 { 0 } else { 100 };
                src[o + 1] = 10;
                src[o + 2] = 20;
                src[o + 3] = 0;
            }
        }
        let out = resample_bgra(&src, 4, 2, (0, 0, 4, 2), 2, 1);
        assert_eq!(out, vec![0, 10, 20, 255, 100, 10, 20, 255]);

        let same = resample_bgra(&src, 4, 2, (0, 0, 4, 2), 4, 2);
        assert_eq!(same.len(), 32);
        assert_eq!(&same[0..4], &[0, 10, 20, 255]);

        let up = resample_bgra(&src, 4, 2, (0, 0, 4, 2), 8, 4);
        assert_eq!(up.len(), 8 * 4 * 4);
        assert_eq!(&up[0..4], &[0, 10, 20, 255]);
        assert_eq!(&up[(7 * 4)..(8 * 4)], &[100, 10, 20, 255]);
    }

    #[test]
    fn composite_crops_window_without_resampling_at_identity_scale() {
        // 4×4 frame where pixel (x, y) = BGRA [x*10, y*10, 7, 255].
        let mut bgra = Vec::new();
        for y in 0..4u8 {
            for x in 0..4u8 {
                bgra.extend_from_slice(&[x * 10, y * 10, 7, 255]);
            }
        }
        let frame = LatestFrame {
            bgra,
            width: 4,
            height: 4,
            display: (0, 0, 4, 4),
            confirmed_at: Instant::now(),
            pts_ns: 1,
            seq: 1,
        };
        let out = composite_bgra(&frame, (1, 1, 2, 2), 2, 2);
        assert_eq!(
            out,
            vec![
                10, 10, 7, 255, 20, 10, 7, 255,
                10, 20, 7, 255, 20, 20, 7, 255,
            ]
        );
        let full = composite_bgra(&frame, (0, 0, 4, 4), 2, 2);
        // Every 2×2 block averages x = {0,1} or {2,3} and y = {0,1} or {2,3}.
        assert_eq!(&full[0..4], &[5, 5, 7, 255]);
        assert_eq!(&full[4..8], &[25, 5, 7, 255]);
        assert_eq!(&full[12..16], &[25, 25, 7, 255]);
    }

    #[test]
    fn solid_composite_keeps_colour_and_sets_opaque_alpha() {
        let frame = solid_frame((0, 0, 10, 10), 5, 5, [1, 2, 3, 0]);
        let out = composite_bgra(&frame, (0, 0, 10, 10), 3, 3);
        assert_eq!(out.len(), 3 * 3 * 4);
        assert!(out.chunks_exact(4).all(|px| px == [1, 2, 3, 255]));
    }

    #[test]
    fn stats_accessors_work_before_any_stream_starts() {
        let state = stream_state();
        assert!(matches!(
            state,
            ScreenStreamState::Stopped | ScreenStreamState::Unavailable | ScreenStreamState::Running
        ));
        let _ = frames_delivered();
        let _ = latest_frame_age_ms();
        let stats = stream_stats();
        let json = serde_json::to_value(&stats).unwrap();
        assert!(json.get("state").is_some());
        assert!(json.get("frames_delivered").is_some());
        assert!(json.get("cache_hits").is_some());
        assert_eq!(
            serde_json::to_value(ScreenStreamState::Stopped).unwrap(),
            serde_json::json!("stopped")
        );
        assert_eq!(
            serde_json::to_value(ScreenStreamState::Running).unwrap(),
            serde_json::json!("running")
        );
    }
}
