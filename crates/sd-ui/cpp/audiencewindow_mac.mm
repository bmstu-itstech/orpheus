#import <AppKit/AppKit.h>
#include "cpp/audiencewindow.h"

void AudienceWindow::configure(QQuickWindow* window, const QRect& monitor, bool identify)
{
    if (!window || !window->isVisible() || monitor.isEmpty())
        return;
    NSView* view = reinterpret_cast<NSView*>(window->winId());
    NSWindow* native = view.window;
    NSScreen* primary = NSScreen.screens.firstObject;
    if (!native || !primary)
        return;

    // Qt's WindowStaysOnTopHint is a floating window, below the macOS menu bar.
    // Raise just this output; never hide the menu/Dock for the operator's app.
    native.level = NSStatusWindowLevel + (identify ? 2 : 1);
    if (!identify) {
        native.hasShadow = NO;
        // Qt uses global points from the top left of the primary screen. AppKit
        // uses the bottom left. Do not use visibleFrame (excludes menu and Dock).
        const NSRect frame = NSMakeRect(monitor.x(), NSMaxY(primary.frame) - monitor.y() - monitor.height(),
                                        monitor.width(), monitor.height());
        if (!NSEqualRects(native.frame, frame))
            [native setFrame:frame display:YES];
    }
}
