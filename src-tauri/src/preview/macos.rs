//! The macOS native preview (ADR-0010 decision 4, ADR-0005 amendment 2026-11-30): an `NSView`
//! whose backing layer is a `CAMetalLayer`, added as the topmost subview of the window's content
//! view, above the WKWebView, so it covers the preview rectangle reported by the UI. The DOM
//! cannot draw over it.
//!
//! The engine renders into the layer on the `preview-render` thread (a surface made from the
//! layer, which wgpu allows off the main thread). Everything else here is AppKit and runs on the
//! main thread: creating the view, its frame, its hidden state and the layer's `contentsScale`.
//! The view is layer-backed (`makeBackingLayer`), so AppKit keeps the layer's bounds in step with
//! the view's frame.

use std::ffi::c_void;
use std::num::NonZeroUsize;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView, NSViewLayerContentsRedrawPolicy, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, CAMetalLayer};
use tauri::WebviewWindow;

use crate::ipc::types::PreviewRect;

define_class!(
    /// The preview view: backed by a `CAMetalLayer`, never drawn by AppKit, and transparent to
    /// the pointer (`hitTest:` returns nil), so presses, moves, the wheel and the CSS cursor
    /// belong to the webview under it (ADR-0005 amendment 2026-11-29).
    #[unsafe(super(NSView))]
    #[name = "CutframePreviewView"]
    struct MetalView;

    impl MetalView {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> Option<Retained<NSView>> {
            None
        }

        #[unsafe(method_id(makeBackingLayer))]
        fn make_backing_layer(&self) -> Retained<CALayer> {
            Retained::into_super(CAMetalLayer::new())
        }

        // The GPU paints every pixel.
        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            true
        }
    }
);

/// The preview view and its layer, stored as addresses so they can be copied to the main
/// thread. Both carry a +1 retain that is never released: the view lives as long as the app
/// (the app exits when the main window closes), so the layer pointer handed to the engine stays
/// valid.
#[derive(Debug, Clone, Copy)]
pub struct MetalPreviewView {
    view: NonZeroUsize,
    layer: NonZeroUsize,
}

#[derive(Debug, thiserror::Error)]
pub enum MetalViewError {
    #[error("not on the main thread")]
    NotMainThread,
    #[error("main window has no NSWindow: {0}")]
    Window(String),
    #[error("main window has no content view")]
    NoContentView,
    #[error("the view's backing layer is not a CAMetalLayer")]
    NoMetalLayer,
}

impl MetalPreviewView {
    /// Creates the hidden preview view above the webview in `main`'s content view. Must run on
    /// the main thread.
    pub fn create(main: &WebviewWindow) -> Result<Self, MetalViewError> {
        let mtm = MainThreadMarker::new().ok_or(MetalViewError::NotMainThread)?;
        let window = main
            .ns_window()
            .map_err(|e| MetalViewError::Window(e.to_string()))?;
        let window = NonNull::new(window.cast::<NSWindow>())
            .ok_or_else(|| MetalViewError::Window("null NSWindow".into()))?;
        // SAFETY: Tauri returns the main window's live `NSWindow`, and we are on the main thread.
        let window = unsafe { window.as_ref() };
        let content = window.contentView().ok_or(MetalViewError::NoContentView)?;

        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        let this = MetalView::alloc(mtm).set_ivars(());
        // SAFETY: `initWithFrame:` is `NSView`'s designated initializer.
        let view: Retained<MetalView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // Hidden until both visibility inputs allow it (ADR-0005 §3), matching
        // `Visibility::INITIAL`.
        view.setHidden(true);
        view.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::Never);
        view.setWantsLayer(true);
        let layer = view
            .layer()
            .ok_or(MetalViewError::NoMetalLayer)?
            .downcast::<CAMetalLayer>()
            .map_err(|_| MetalViewError::NoMetalLayer)?;
        layer.setContentsScale(window.backingScaleFactor());
        // The UI reports the rectangle from the webview's top-left corner. Between a window
        // resize and the UI's next report, keep the distance to the top edge, like the webview.
        view.setAutoresizingMask(if content.isFlipped() {
            NSAutoresizingMaskOptions::ViewMaxYMargin
        } else {
            NSAutoresizingMaskOptions::ViewMinYMargin
        });
        // Last subview = topmost: above the WKWebView.
        content.addSubview(&view);

        let this = Self {
            view: NonNull::from(&**view).expose_provenance(),
            layer: NonNull::from(&*layer).expose_provenance(),
        };
        // Keep a +1 retain on both for the app's lifetime (see `MetalPreviewView`).
        std::mem::forget(view);
        std::mem::forget(layer);
        Ok(this)
    }

    /// The `CAMetalLayer` the engine renders into.
    pub fn metal_layer(&self) -> NonNull<c_void> {
        NonNull::with_exposed_provenance(self.layer)
    }

    /// Moves the view over `rect` (physical pixels from the webview's top-left corner, as the UI
    /// reports them) and keeps the layer's `contentsScale` on the window's backing scale. Never
    /// changes its visibility: only [`Self::set_visible`] does, so a resize cannot show a preview
    /// the UI has hidden (ADR-0005 §3). Call on the main thread.
    pub fn set_rect(self, rect: PreviewRect) {
        let Some(mtm) = MainThreadMarker::new() else {
            tracing::error!("the preview view was moved off the main thread");
            return;
        };
        let view = self.view(mtm);
        // The view is a subview of the content view (`create`).
        let Some(window) = view.window() else {
            return;
        };
        let Some(content) = window.contentView() else {
            return;
        };
        let scale = window.backingScaleFactor();
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let frame = frame_in_points(
            rect,
            scale,
            content.isFlipped(),
            content.bounds().size.height,
        );
        view.setFrame(frame);
        if let Some(layer) = view.layer() {
            layer.setContentsScale(scale);
        }
    }

    /// Call on the main thread.
    pub fn set_visible(self, visible: bool) {
        let Some(mtm) = MainThreadMarker::new() else {
            tracing::error!("the preview view was shown or hidden off the main thread");
            return;
        };
        self.view(mtm).setHidden(!visible);
    }

    fn view(self, _mtm: MainThreadMarker) -> &'static NSView {
        // SAFETY: `view` is the +1 retained `NSView` from `create`, never released, and the
        // marker proves we are on the main thread, where AppKit objects may be used.
        unsafe { NonNull::<NSView>::with_exposed_provenance(self.view).as_ref() }
    }
}

/// The view's frame in its superview: `rect` (physical pixels, y down from the top) divided by
/// the backing `scale`, flipped to AppKit's y-up coordinates unless the superview is flipped.
fn frame_in_points(rect: PreviewRect, scale: f64, flipped: bool, superview_height: f64) -> NSRect {
    let x = f64::from(rect.x) / scale;
    let top = f64::from(rect.y) / scale;
    let width = f64::from(rect.width) / scale;
    let height = f64::from(rect.height) / scale;
    let y = if flipped {
        top
    } else {
        superview_height - top - height
    };
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_physical_pixels_to_flipped_points() {
        let rect = PreviewRect {
            x: 200,
            y: 100,
            width: 640,
            height: 360,
        };
        let frame = frame_in_points(rect, 2.0, false, 800.0);
        assert_eq!(frame.origin.x, 100.0);
        assert_eq!(frame.origin.y, 800.0 - 50.0 - 180.0);
        assert_eq!(frame.size.width, 320.0);
        assert_eq!(frame.size.height, 180.0);

        let frame = frame_in_points(rect, 1.0, true, 800.0);
        assert_eq!(frame.origin.y, 100.0);
        assert_eq!(frame.size.height, 360.0);
    }
}
