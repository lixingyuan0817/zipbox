use std::cell::RefCell;
use std::sync::Mutex;

use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained, rc::Weak};
use objc2_app_kit::{
    NSEvent, NSPasteboard, NSPasteboardNameDrag, NSPasteboardTypeFileURL, NSScreen, NSView,
    NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{
    NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};
use zipbox_platform::IslandDragEvent;

const TOP_MARGIN: f64 = 8.0;
const MONITOR_INTERVAL: f64 = 0.05;

thread_local! {
    static ISLAND: RefCell<Option<Weak<NSWindow>>> = const { RefCell::new(None) };
    static MONITOR: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
}

fn native_window(ns_view: usize) -> Option<Retained<NSWindow>> {
    MainThreadMarker::new()?;
    if ns_view == 0 {
        return None;
    }
    let view = unsafe { &*(ns_view as *const NSView) };
    view.window()
}

pub fn attach_island(ns_view: usize, feeding: bool) {
    let Some(window) = native_window(ns_view) else {
        return;
    };
    if feeding {
        window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
        window.setHidesOnDeactivate(false);
        window.setHasShadow(false);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    }
    ISLAND.with(|island| *island.borrow_mut() = Some(Weak::new(&window)));
}

fn contains(frame: NSRect, point: NSPoint) -> bool {
    point.x >= frame.origin.x
        && point.x < frame.origin.x + frame.size.width
        && point.y >= frame.origin.y
        && point.y < frame.origin.y + frame.size.height
}

fn position_island(window: &NSWindow, on_cursor_monitor: bool, mtm: MainThreadMarker) {
    let screen = if on_cursor_monitor {
        let cursor = NSEvent::mouseLocation();
        NSScreen::screens(mtm)
            .to_vec()
            .into_iter()
            .find(|screen| contains(screen.frame(), cursor))
    } else {
        None
    }
    .or_else(|| window.screen())
    .or_else(|| NSScreen::mainScreen(mtm));
    let Some(screen) = screen else {
        return;
    };
    let visible = screen.visibleFrame();
    let frame = window.frame();
    let origin = NSPoint::new(
        visible.origin.x + (visible.size.width - frame.size.width) / 2.0,
        visible.origin.y + visible.size.height - frame.size.height - TOP_MARGIN,
    );
    if (frame.origin.x - origin.x).abs() > 0.5 || (frame.origin.y - origin.y).abs() > 0.5 {
        window.setFrameOrigin(origin);
    }
}

pub fn present_island(ns_view: usize, feeding: bool, on_cursor_monitor: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Some(window) = native_window(ns_view) else {
        return false;
    };
    if feeding {
        position_island(&window, on_cursor_monitor, mtm);
    }
    window.orderFrontRegardless();
    true
}

pub fn hide_island(ns_view: usize) {
    if let Some(window) = native_window(ns_view) {
        window.orderOut(None);
    }
}

pub fn prepare_island_morph(
    source_view: usize,
    target_view: usize,
) -> Option<([f32; 4], [f32; 4])> {
    let source_window = native_window(source_view)?;
    let target_window = native_window(target_view)?;
    let screen = source_window.screen()?.visibleFrame();
    let source = source_window.frame();
    let target_size = target_window.frame().size;
    target_window.setFrame_display(
        NSRect::new(
            NSPoint::new(
                screen.origin.x + (screen.size.width - target_size.width) / 2.0,
                screen.origin.y + (screen.size.height - target_size.height) / 2.0,
            ),
            target_size,
        ),
        false,
    );
    let target = target_window.frame();
    let left = (source.origin.x.min(target.origin.x) - 16.0).max(screen.origin.x);
    let bottom = (source.origin.y.min(target.origin.y) - 16.0).max(screen.origin.y);
    let right = ((source.origin.x + source.size.width).max(target.origin.x + target.size.width)
        + 16.0)
        .min(screen.origin.x + screen.size.width);
    let top = ((source.origin.y + source.size.height).max(target.origin.y + target.size.height)
        + 16.0)
        .min(screen.origin.y + screen.size.height);
    source_window.setIgnoresMouseEvents(true);
    source_window.setFrame_display(
        NSRect::new(
            NSPoint::new(left, bottom),
            NSSize::new(right - left, top - bottom),
        ),
        true,
    );
    ISLAND.with(|island| *island.borrow_mut() = None);
    let overlay = source_window.frame();
    let local = |rect: NSRect| {
        [
            (rect.origin.x - overlay.origin.x) as f32,
            (overlay.origin.y + overlay.size.height - rect.origin.y - rect.size.height) as f32,
            rect.size.width as f32,
            rect.size.height as f32,
        ]
    };
    Some((local(source), local(target)))
}

struct DragState {
    change_count: isize,
    pressed: bool,
    detected: bool,
}

impl DragState {
    fn sample(
        &mut self,
        pressed: bool,
        change_count: isize,
        offers_files: impl FnOnce() -> bool,
    ) -> (bool, bool) {
        let released = self.pressed && !pressed;
        let changed = self.change_count != change_count;
        self.pressed = pressed;
        self.change_count = change_count;
        if !pressed {
            self.detected = false;
            return (false, released);
        }
        let started = !self.detected && changed && offers_files();
        self.detected |= started;
        (started, false)
    }
}

fn offers_files(pasteboard: &NSPasteboard) -> bool {
    pasteboard.types().is_some_and(|types| {
        types.containsObject(unsafe { NSPasteboardTypeFileURL })
            || types.containsObject(&NSString::from_str("NSFilenamesPboardType"))
    })
}

pub fn start_drag_monitor(
    callback: Box<dyn Fn(IslandDragEvent) + Send + Sync>,
) -> Result<(), String> {
    let Some(_mtm) = MainThreadMarker::new() else {
        return Err(zipbox_i18n::tr("暂存区拖动监听必须在主线程启动").to_string());
    };
    if MONITOR.with(|monitor| monitor.borrow().is_some()) {
        return Ok(());
    }
    let pasteboard = NSPasteboard::pasteboardWithName(unsafe { NSPasteboardNameDrag });
    let state = Mutex::new(DragState {
        change_count: pasteboard.changeCount(),
        pressed: false,
        detected: false,
    });
    // The drag pasteboard's change count distinguishes current drags from stale file types.
    let tick = RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| {
        let Some(_mtm) = MainThreadMarker::new() else {
            return;
        };
        let pressed = NSEvent::pressedMouseButtons() & 1 != 0;
        let pasteboard = NSPasteboard::pasteboardWithName(unsafe { NSPasteboardNameDrag });
        let (started, released) =
            state
                .lock()
                .unwrap()
                .sample(pressed, pasteboard.changeCount(), || {
                    offers_files(&pasteboard)
                });
        if started {
            callback(IslandDragEvent::FileDragStarted);
        }

        let window = ISLAND.with(|island| island.borrow().as_ref().and_then(Weak::load));
        let frame = window
            .filter(|window| window.isVisible())
            .map(|window| window.frame());
        let cursor = NSEvent::mouseLocation();
        let over_island = frame.is_some_and(|frame| contains(frame, cursor));
        if released {
            callback(IslandDragEvent::PointerUp { over_island });
        } else if pressed && let Some(frame) = frame {
            let eye_x = ((cursor.x - frame.origin.x) / frame.size.width * 2.0 - 1.0)
                .clamp(-1.0, 1.0) as f32;
            let eye_y = (1.0 - (cursor.y - frame.origin.y) / frame.size.height * 2.0)
                .clamp(-1.0, 1.0) as f32;
            callback(IslandDragEvent::PointerMoved {
                over_island,
                eye_x,
                eye_y,
            });
        }
    });
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(MONITOR_INTERVAL, true, &tick);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        MONITOR.with(|monitor| *monitor.borrow_mut() = Some(timer));
    }
    Ok(())
}

pub fn stop_drag_monitor() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    if let Some(timer) = MONITOR.with(|monitor| monitor.borrow_mut().take()) {
        timer.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_new_file_drags_while_pressed() {
        let mut state = DragState {
            change_count: 1,
            pressed: false,
            detected: false,
        };
        assert_eq!(state.sample(true, 1, || true), (false, false));
        assert_eq!(state.sample(true, 2, || false), (false, false));
        assert_eq!(state.sample(true, 3, || true), (true, false));
        assert_eq!(state.sample(true, 4, || true), (false, false));
        assert_eq!(state.sample(false, 4, || true), (false, true));
        assert_eq!(state.sample(false, 5, || true), (false, false));
        assert_eq!(state.sample(true, 5, || true), (false, false));
        assert_eq!(state.sample(true, 6, || true), (true, false));
    }
}
