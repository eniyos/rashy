//! AppKit host for the minimal notch overlay. A worker thread runs the animation; the main thread
//! owns the fixed-size, click-through NSPanel anchored top-centre.
use super::*;
use crate::companion::CompanionState;
use rashy_cursor::panel::{image_from_pixmap, new_panel, on_main, show_image};
use objc2::rc::Retained;
use objc2::{define_class, msg_send, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSEvent, NSPanel, NSScreen, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use parking_lot::Mutex;
use rune::{AppHandle, Shortcut, ShortcutId, ShortcutPhase, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use std::cell::RefCell;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};

pub(super) use rashy_cursor::panel::escape_down;

/// Re-centers the notch after a display change and refreshes Reduce Motion while idle.
const IDLE_CHECK: Duration = Duration::from_millis(1500);

/// The panel lives on the main thread, so there is nothing to carry around here.
#[derive(Clone, Copy)]
pub(super) struct Window;

enum Input {
    Wake,
    Toggle,
    /// Hold-to-talk voice key phase: `Pressed` starts listening, `Released` stops and flushes.
    MicHold(ShortcutPhase),
    Lens,
    RightClick,
    /// Pointer position in window points (top-left origin).
    Hover(f64, f64),
    Leave,
    /// Click position in window points (top-left origin).
    Click(f64, f64),
}

static INPUT: OnceLock<Sender<Input>> = OnceLock::new();
static BACKING_SCALE: AtomicU32 = AtomicU32::new(0);
/// `NSWorkspace.accessibilityDisplayShouldReduceMotion`, read on the main thread and passed to
/// the worker through this flag.
static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);
/// Whether the panel currently accepts mouse events (pointer over the painted shape). The
/// transparent parts of the fixed window stay click-through via `ignoresMouseEvents`.
static POINTER_INTERACTIVE: AtomicBool = AtomicBool::new(false);
/// Only the newest frame matters when the main thread falls behind.
static NEXT_FRAME: Mutex<Option<(Pixmap, f32)>> = Mutex::new(None);
/// Screen / notch measurements, refreshed on the main thread and picked up by the worker.
static SCREEN: Mutex<ScreenMetrics> = Mutex::new(ScreenMetrics {
    frame_w: 1470.0,
    frame_h: 956.0,
    safe_top: 32.0,
    aux_left_w: 645.5,
    aux_right_w: 645.5,
    menubar_h: 32.0,
});
static HOTKEY: Mutex<Option<(AppHandle<CompanionState>, Option<ShortcutId>)>> = Mutex::new(None);

thread_local! {
    static UI: RefCell<Option<(Retained<NSPanel>, Option<Tray>)>> = const { RefCell::new(None) };
}

fn send(input: Input) {
    if let Some(tx) = INPUT.get() {
        let _ = tx.send(input);
    }
}

pub fn wake() {
    send(Input::Wake);
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    struct NotchView;

    impl NotchView {
        // The app is usually in the background, so the first click has to count.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        // Per-pixel click-through: only points inside the painted shape belong to this view, so
        // the transparent margins of the fixed maximum-size window pass clicks to apps underneath.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let bounds = self.bounds();
            let y_top = bounds.size.height - point.y;
            if hit_allows_click(point.x as f32, y_top as f32) {
                let view: &NSView = self;
                view as *const NSView as *mut NSView
            } else {
                std::ptr::null_mut()
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let (x, y) = self.top_left(event);
            send(Input::Hover(x, y));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            send(Input::Leave);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let (x, y) = self.top_left(event);
            send(Input::Click(x, y));
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, _event: &NSEvent) {
            send(Input::RightClick);
        }
    }
);

impl NotchView {
    fn top_left(&self, event: &NSEvent) -> (f64, f64) {
        let at = self.convertPoint_fromView(event.locationInWindow(), None);
        (at.x, self.bounds().size.height - at.y)
    }
}

fn reduce_motion_enabled() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn create(mtm: MainThreadMarker, open_companion: Arc<AtomicBool>, quit: Arc<AtomicBool>, chord: &str) {
    if let Some(screen) = NSScreen::screens(mtm).firstObject() {
        BACKING_SCALE.store((screen.backingScaleFactor() as f32).to_bits(), Ordering::Relaxed);
        *SCREEN.lock() = screen_metrics(&screen);
    }
    REDUCE_MOTION.store(reduce_motion_enabled(), Ordering::Relaxed);
    let panel = new_panel(mtm, "Rashy Dynamic Notch");
    let view: Retained<NotchView> = unsafe { msg_send![NotchView::alloc(mtm), init] };
    let area = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            NSRect::ZERO,
            NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect,
            Some(&view),
            None,
        )
    };
    view.addTrackingArea(&area);
    view.setWantsLayer(true);
    panel.setContentView(Some(&view));
    // Click-through until a frame shows the pointer over the painted shape.
    panel.setIgnoresMouseEvents(true);

    let logo = include_bytes!(concat!(env!("OUT_DIR"), "/logo.rgba")).to_vec();
    let spec = TraySpec::new("rashy", "Rashy", TrayIcon::rgba(256, 256, logo))
        .tooltip(format!("Rashy · Hold {chord} to talk · Click to toggle the mic · Right-click to open or quit"))
        .menu(vec![
            TrayItem::action(TrayCommand::Open.id().to_string(), "Open Rashy"),
            TrayItem::action(TrayCommand::Quit.id().to_string(), "Quit Rashy"),
        ]);
    let tray = Tray::new(spec, move |event| match event {
        TrayEvent::Activate { .. } => send(Input::Toggle),
        TrayEvent::Menu(id) => {
            if let Some(command) = id.parse().ok().and_then(TrayCommand::from_id) {
                command.signal(&open_companion, &quit);
            }
        }
        _ => {}
    });
    if let Err(e) = &tray {
        tracing::warn!("Menu bar icon unavailable: {e}");
    }
    TRAY_READY.store(tray.is_ok(), Ordering::Release);
    UI.set(Some((panel, tray.ok())));
}

/// Reads the screen metrics and Reduce Motion pref on the main thread and hands changes to the
/// worker, so display changes and the accessibility setting are noticed even while idle.
fn refresh_environment() {
    on_main(|mtm| {
        let mut changed = false;
        let rm = reduce_motion_enabled();
        if REDUCE_MOTION.swap(rm, Ordering::Relaxed) != rm {
            changed = true;
        }
        if let Some(screen) = NSScreen::screens(mtm).firstObject() {
            let backing = (screen.backingScaleFactor() as f32).max(1.0);
            if BACKING_SCALE.swap(backing.to_bits(), Ordering::Relaxed) != backing.to_bits() {
                changed = true;
            }
            let measured = screen_metrics(&screen);
            let mut slot = SCREEN.lock();
            if *slot != measured {
                *slot = measured;
                changed = true;
            }
        }
        if changed {
            wake();
        }
    });
}

pub(super) fn run_notch_window(shared: Arc<NotchShared>) -> Result<()> {
    let (tx, rx) = channel();
    INPUT.set(tx).map_err(|_| anyhow!("The notch is already running"))?;
    let (open_companion, quit) = (Arc::clone(&shared.open_companion), Arc::clone(&shared.quit));
    let chord = shared.config.read().hotkeys.toggle_notch.clone();
    on_main(move |mtm| create(mtm, open_companion, quit, &chord));
    wake();

    let mut next_frame = Instant::now();
    let mut next_check = Instant::now();
    loop {
        let (animating, gap) = state_slot()
            .lock()
            .as_ref()
            .map_or((false, ACTIVE_FRAME), |st| (st.timer_running, st.frame_gap));
        let deadline = if animating { next_frame } else { next_check };
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(input) => handle(input),
            Err(RecvTimeoutError::Timeout) => {
                let animating_now = {
                    if let Some(st) = state_slot().lock().as_mut() {
                        st.scale = f32::from_bits(BACKING_SCALE.load(Ordering::Relaxed)).max(1.0);
                        st.metrics = notch_metrics(*SCREEN.lock());
                        st.reduce_motion = REDUCE_MOTION.load(Ordering::Relaxed);
                        st.timer_running
                    } else {
                        false
                    }
                };
                if !animating {
                    refresh_environment();
                }
                next_check = Instant::now() + IDLE_CHECK;
                if animating_now {
                    next_frame = Instant::now() + gap;
                    tick_notch_animation(Window);
                } else {
                    render_and_present(Window);
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn handle(input: Input) {
    match input {
        Input::Toggle => toggle_mic(Window),
        Input::MicHold(phase) => hold_mic(Window, phase),
        Input::Lens => trigger_dive_lens_point(Window),
        Input::RightClick => toggle_mic(Window),
        Input::Wake => {
            if let Some(st) = state_slot().lock().as_mut() {
                st.last_tick = Instant::now();
                st.frame_gap = ACTIVE_FRAME;
                ensure_timer(Window, st, true);
            }
        }
        Input::Click(x, y) => handle_notch_click(Window, x as f32, y as f32),
        Input::Hover(x, y) => {
            let tick = {
                let mut guard = state_slot().lock();
                let Some(st) = guard.as_mut() else { return };
                let before = (st.pointer_inside, st.hovered_stop);
                pointer_moved(st, x as f32, y as f32);
                let changed = before != (st.pointer_inside, st.hovered_stop);
                let fading = st.pointer_inside && st.stop_vis < 0.999
                    || !st.pointer_inside && st.stop_vis > 0.001;
                let tick = changed || fading;
                if tick {
                    st.last_tick = Instant::now();
                    ensure_timer(Window, st, true);
                }
                tick
            };
            if tick {
                tick_notch_animation(Window);
            }
        }
        Input::Leave => {
            let tick = {
                let mut guard = state_slot().lock();
                let Some(st) = guard.as_mut() else { return };
                let before = (st.pointer_inside, st.hovered_stop);
                pointer_left(st);
                let tick = before != (false, false) || st.stop_vis > 0.001;
                if tick {
                    st.last_tick = Instant::now();
                    ensure_timer(Window, st, true);
                }
                tick
            };
            if tick {
                tick_notch_animation(Window);
            }
        }
    }
}

pub(super) fn ensure_timer(_: Window, st: &mut NotchWindowState, run: bool) {
    st.timer_running = run;
}

/// The next frame shows the panel again.
pub(super) fn hide(_: Window) {
    POINTER_INTERACTIVE.store(false, Ordering::Release);
    on_main(|_| {
        UI.with_borrow(|ui| {
            if let Some((panel, _)) = ui {
                panel.setIgnoresMouseEvents(true);
                panel.orderOut(None);
            }
        });
    });
}

/// Presents the full fixed-size window frame anchored top-centre. The window rect never changes
/// while the shape animates; only the pixels inside it do.
pub(super) fn present(_: Window, frame: &Pixmap, scale: f32) {
    let scale = scale.max(1.0);
    if NEXT_FRAME.lock().replace((frame.clone(), scale)).is_some() {
        return; // The main thread has yet to draw the frame this one replaces.
    }
    on_main(|mtm| {
        let Some((frame, scale)) = NEXT_FRAME.lock().take() else { return };
        let Some(screen) = NSScreen::screens(mtm).firstObject() else { return };
        let backing = (screen.backingScaleFactor() as f32).max(1.0);
        if BACKING_SCALE.swap(backing.to_bits(), Ordering::Relaxed) != backing.to_bits() {
            wake();
        }
        let rm = reduce_motion_enabled();
        if REDUCE_MOTION.swap(rm, Ordering::Relaxed) != rm {
            wake();
        }
        let measured = screen_metrics(&screen);
        {
            let mut slot = SCREEN.lock();
            if *slot != measured {
                *slot = measured;
                wake();
            }
        }
        let Some(image) = image_from_pixmap(&frame) else { return };
        let size = NSSize::new(frame.width() as f64 / scale as f64, frame.height() as f64 / scale as f64);
        let rect = notch_window_rect(screen.frame(), size);
        // The window covers a fixed maximum-size rectangle, but only the painted shape should
        // take clicks. AppKit's per-window `ignoresMouseEvents` is the reliable cross-app
        // click-through switch: on the main thread each frame we compare the real pointer with
        // the published shape hit region and flip the panel accordingly.
        let mouse = NSEvent::mouseLocation();
        let x_pt = mouse.x - rect.origin.x;
        let y_top_pt = (rect.origin.y + rect.size.height) - mouse.y;
        let inside = hit_allows_click(x_pt as f32, y_top_pt as f32);
        UI.with_borrow(|ui| {
            if let Some((panel, _)) = ui {
                show_image(panel, rect, &image, 1.0);
                if !panel.isVisible() {
                    panel.orderFrontRegardless();
                }
                let was_inside = POINTER_INTERACTIVE.swap(inside, Ordering::AcqRel);
                if inside != was_inside {
                    panel.setIgnoresMouseEvents(!inside);
                    if inside {
                        send(Input::Hover(x_pt, y_top_pt));
                    } else {
                        send(Input::Leave);
                    }
                }
            }
        });
    });
}

/// Reads the DynamicNotchKit screen metrics: the physical notch from the auxiliary top areas and
/// the safe area inset, plus the menubar height from `visibleFrame`.
fn screen_metrics(screen: &NSScreen) -> ScreenMetrics {
    let frame = screen.frame();
    let visible = screen.visibleFrame();
    let safe_top = screen.safeAreaInsets().top as f32;
    let area_w = |r: NSRect| {
        if r.size.width > 1.0 && r.size.height > 1.0 {
            r.size.width as f32
        } else {
            0.0
        }
    };
    let frame_max_y = frame.origin.y + frame.size.height;
    let visible_max_y = visible.origin.y + visible.size.height;
    ScreenMetrics {
        frame_w: frame.size.width as f32,
        frame_h: frame.size.height as f32,
        safe_top,
        aux_left_w: area_w(screen.auxiliaryTopLeftArea()),
        aux_right_w: area_w(screen.auxiliaryTopRightArea()),
        menubar_h: (frame_max_y - visible_max_y).max(0.0) as f32,
    }
}

/// Top-centre of the screen: the fixed maximum-size window stays put, flush with the top edge.
fn notch_window_rect(screen: NSRect, size: NSSize) -> NSRect {
    let x = screen.origin.x + (screen.size.width - size.width) / 2.0;
    let y = screen.origin.y + screen.size.height - size.height;
    NSRect::new(NSPoint::new(x, y), size)
}

fn parse_hotkey(spec: &str) -> Result<Shortcut> {
    anyhow::ensure!(spec.contains('+'), "Include Cmd, Ctrl, Option or Shift");
    spec.parse().map_err(|_| anyhow!("Use Cmd, Ctrl, Shift or Option with Space, a letter, number or function key"))
}

/// Global shortcuts need Rune's running event loop, so the companion hands over its handle.
pub fn attach(handle: AppHandle<CompanionState>) {
    let hotkeys = state_slot().lock().as_ref().map(|st| st.shared.config.read().hotkeys.clone());
    let hotkeys = hotkeys.unwrap_or_default();
    let (chord, lens) = (hotkeys.toggle_notch, hotkeys.dive_lens);
    if !parse_hotkey(&lens).is_ok_and(|key| handle.register_shortcut(key, |_, _| send(Input::Lens)).is_ok()) {
        tracing::debug!("Dive Lens shortcut {lens} unavailable.");
    }
    *HOTKEY.lock() = Some((handle, None));
    if let Err(e) = rebind("", &chord) {
        tracing::warn!("Shortcut {chord} unavailable ({e}). Use the tray icon or change it in Controls.");
    }
}

pub fn registered() -> bool {
    HOTKEY.lock().as_ref().is_some_and(|(_, id)| id.is_some())
}

pub fn rebind(previous: &str, requested: &str) -> Result<()> {
    let chord = parse_hotkey(requested)?;
    let mut slot = HOTKEY.lock();
    let (handle, id) = slot.as_mut().ok_or_else(|| anyhow!("The notch is still starting"))?;
    if id.is_some() && parse_hotkey(previous).ok().as_ref() == Some(&chord) {
        return Ok(());
    }
    // The voice key is hold-to-talk: Rune delivers Pressed on key-down and Released on key-up
    // (and synthesizes Released if the registration is removed while held).
    let new = handle
        .register_hold_shortcut(chord, |_, event, _| send(Input::MicHold(event.phase)))
        .map_err(|_| anyhow!("Shortcut unavailable. Try a different combination."))?;
    if let Some(old) = id.replace(new) {
        let _ = handle.unregister_shortcut(old);
    }
    Ok(())
}

/// Rune drops its registrations when its loop ends. This removes the menu bar icon.
pub fn release_shortcut() {
    TRAY_READY.store(false, Ordering::Release);
    HOTKEY.lock().take();
    UI.take();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_shortcuts() {
        for valid in ["Alt+Shift+Space", "Cmd+Shift+K", " Ctrl + alt + k ", "Shift+F9"] {
            assert!(parse_hotkey(valid).is_ok(), "{valid}");
        }
        for invalid in ["", "Alt", "A", "Alt+Shift+X+Y", "Ctrl+Ctrl+K", "Alt+Unknown"] {
            assert!(parse_hotkey(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn fixed_window_sits_top_centre_and_never_resizes() {
        let screen = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1470.0, 956.0));
        // Maximum window size (125% target + 1 pt headroom on the 179×32 pt notch): 332×68 pt.
        let (w, h) = window_size_pt(notch_metrics(ScreenMetrics::fallback()));
        assert_eq!((w, h), (332.0, 68.0));
        let origin = notch_window_rect(screen, NSSize::new(332.0, 68.0)).origin;
        assert_eq!((origin.x, origin.y), ((1470.0 - 332.0) / 2.0, 956.0 - 68.0));
        // Floating max window (125% of 280×44 + headroom): 351×56 pt, also top-centre.
        let (fw, fh) = window_size_pt(notch_metrics(ScreenMetrics::floating(24.0)));
        assert_eq!((fw, fh), (351.0, 56.0));
        let f_origin = notch_window_rect(screen, NSSize::new(351.0, 56.0)).origin;
        assert_eq!((f_origin.x, f_origin.y), ((1470.0 - 351.0) / 2.0, 956.0 - 56.0));
    }
}
