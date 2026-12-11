use objc2::MainThreadMarker;
use objc2_app_kit::NSView;

/// The island window is created at its final top-center position by GPUI, so
/// no native handle bookkeeping is needed here yet.
pub fn attach_island(_ns_view: usize) {}

pub fn present_island(ns_view: usize, visible: bool, _on_cursor_monitor: bool) -> bool {
    if ns_view == 0 {
        return false;
    }
    let Some(_main_thread) = MainThreadMarker::new() else {
        return false;
    };
    let view = unsafe { &*(ns_view as *const NSView) };
    let Some(window) = view.window() else {
        return false;
    };
    if visible {
        window.orderFrontRegardless();
    }
    true
}

pub fn hide_island(ns_view: usize) {
    if ns_view == 0 {
        return;
    }
    let Some(_main_thread) = MainThreadMarker::new() else {
        return;
    };
    let view = unsafe { &*(ns_view as *const NSView) };
    if let Some(window) = view.window() {
        window.orderOut(None);
    }
}

pub fn start_drag_monitor(
    _callback: Box<dyn Fn(zipbox_platform::IslandDragEvent) + Send + Sync>,
) -> Result<(), String> {
    Err("macOS 暂存区拖动监听尚未启用".to_string())
}
