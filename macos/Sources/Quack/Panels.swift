import AppKit
import SwiftUI

/// The overlay window. Non-activating: clicking a result pill does not take
/// focus from the app under test; only a text field (or the card's background)
/// makes the panel key, and even then the other app stays active.
final class OverlayPanel: NSPanel {
    init(size: NSSize) {
        super.init(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        level = .floating
        hidesOnDeactivate = false
        isFloatingPanel = true
        becomesKeyOnlyIfNeeded = true
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        isReleasedWhenClosed = false
        minSize = Geometry.minSize
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    /// `content` fills the window; resize edges sit on top of it along the border.
    func setContent(_ content: NSView, resizable: Bool) {
        let box = NSView(frame: NSRect(origin: .zero, size: frame.size))
        box.autoresizingMask = [.width, .height]
        content.frame = box.bounds
        content.autoresizingMask = [.width, .height]
        box.addSubview(content)
        if resizable {
            for e: Geometry.Edges in [.left, .right, .top, .bottom, [.top, .left], [.top, .right], [.bottom, .left], [.bottom, .right]] {
                box.addSubview(ResizeEdge(edges: e, in: box.bounds))
            }
        }
        contentView = box
    }
}

/// A band along one edge (or a corner square) that resizes the window when
/// dragged. AppKit gives borderless windows no resize edges of their own.
final class ResizeEdge: NSView {
    private let edges: Geometry.Edges
    private var startMouse = NSPoint.zero
    private var startFrame = NSRect.zero

    init(edges: Geometry.Edges, in b: NSRect) {
        self.edges = edges
        let g: CGFloat = 6, c: CGFloat = 14
        var f = NSRect.zero
        var mask: NSView.AutoresizingMask = []
        let horizontal = edges.contains(.left) || edges.contains(.right)
        let vertical = edges.contains(.top) || edges.contains(.bottom)
        if horizontal && vertical {
            f.size = NSSize(width: c, height: c)
            f.origin.x = edges.contains(.left) ? 0 : b.width - c
            f.origin.y = edges.contains(.bottom) ? 0 : b.height - c
            mask = [edges.contains(.left) ? .maxXMargin : .minXMargin, edges.contains(.bottom) ? .maxYMargin : .minYMargin]
        } else if horizontal {
            f = NSRect(x: edges.contains(.left) ? 0 : b.width - g, y: c, width: g, height: b.height - 2 * c)
            mask = [.height, edges.contains(.left) ? .maxXMargin : .minXMargin]
        } else {
            f = NSRect(x: c, y: edges.contains(.bottom) ? 0 : b.height - g, width: b.width - 2 * c, height: g)
            mask = [.width, edges.contains(.bottom) ? .maxYMargin : .minYMargin]
        }
        super.init(frame: f)
        autoresizingMask = mask
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    override var mouseDownCanMoveWindow: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func resetCursorRects() { addCursorRect(bounds, cursor: cursor) }

    private var cursor: NSCursor {
        if #available(macOS 15.0, *) {
            let pos: NSCursor.FrameResizePosition = switch edges {
            case .left: .left
            case .right: .right
            case .top: .top
            case .bottom: .bottom
            case [.top, .left]: .topLeft
            case [.top, .right]: .topRight
            case [.bottom, .left]: .bottomLeft
            default: .bottomRight
            }
            return NSCursor.frameResize(position: pos, directions: .all)
        }
        if edges == .left || edges == .right { return .resizeLeftRight }
        if edges == .top || edges == .bottom { return .resizeUpDown }
        return .crosshair
    }

    override func mouseDown(with event: NSEvent) {
        startMouse = NSEvent.mouseLocation
        startFrame = window?.frame ?? .zero
    }

    override func mouseDragged(with event: NSEvent) {
        guard let w = window else { return }
        let p = NSEvent.mouseLocation
        w.setFrame(Geometry.resized(startFrame, edges: edges, dx: p.x - startMouse.x, dy: p.y - startMouse.y, min: w.minSize), display: true)
    }
}

/// SwiftUI background that moves its window with the system's own drag (smooth,
/// no pointer-delta feedback). Calls `onClick` when the mouse went up without moving.
struct WindowDragArea: NSViewRepresentable {
    var makesKey = true
    var onClick: (() -> Void)?

    func makeNSView(context: Context) -> DragView {
        let v = DragView()
        v.makesKey = makesKey
        v.onClick = onClick
        return v
    }

    func updateNSView(_ v: DragView, context: Context) {
        v.makesKey = makesKey
        v.onClick = onClick
    }

    final class DragView: NSView {
        var makesKey = true
        var onClick: (() -> Void)?
        override var mouseDownCanMoveWindow: Bool { false }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func mouseDown(with event: NSEvent) {
            guard let w = window else { return }
            // A click on the card's background is how the tester gives Quack the keyboard (J, K, 1-9).
            if makesKey { w.makeKey() }
            let before = w.frame.origin
            w.performDrag(with: event)
            if w.frame.origin == before { onClick?() }
        }
    }
}

/// Hosting view that acts on the first click even while the panel is not key.
final class FirstClickHostingView<Content: View>: NSHostingView<Content> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}
