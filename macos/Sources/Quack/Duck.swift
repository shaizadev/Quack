import AppKit
import SwiftUI

/// Quack, alive. The shapes and their timing come from quack-core's `motion`,
/// shared with the egui app; this only fills and strokes them. Between moves,
/// and while its window is hidden, no timer runs.
struct DuckView: View {
    let mood: String
    let size: CGSize

    init(_ mood: String, width: CGFloat, height: CGFloat) {
        self.mood = mood
        size = CGSize(width: width, height: height)
    }

    var body: some View {
        // Room around the box for hops and flips, without taking space in the layout.
        let room = size.height * 0.35
        DuckCanvas(mood: mood, room: room)
            .frame(width: size.width + room * 2, height: size.height + room * 2)
            .padding(-room)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

/// The docked duck, filling its window at the screen edge.
struct DockDuck: View {
    let mood: String
    let left: Bool
    let hover: Bool
    /// Goes up each time the card is minimized, so the duck makes its entrance.
    let entrance: Int

    var body: some View { DuckCanvas(mood: mood, dock: .init(left: left, hover: hover, entrance: entrance)) }
}

private struct DuckCanvas: NSViewRepresentable {
    struct Dock: Equatable {
        var left: Bool
        var hover: Bool
        var entrance: Int
    }

    let mood: String
    var room: CGFloat = 0
    var dock: Dock?

    func makeNSView(context: Context) -> DuckNSView { DuckNSView(mood: mood, docked: dock != nil) }

    func updateNSView(_ v: DuckNSView, context: Context) {
        v.room = room
        if let dock {
            if dock.entrance != v.dock?.entrance { v.motion.enter(now: v.now) }
            if dock.hover != (v.dock?.hover ?? false) { v.motion.hover(on: dock.hover, now: v.now) }
            v.dock = dock
        }
        v.mood = mood
        v.tick()
    }

    final class DuckNSView: NSView {
        let motion: DuckMotion
        var mood: String
        var room: CGFloat = 0
        var dock: Dock?
        private var shapes: [DuckShape] = []
        private var timer: Timer?

        init(mood: String, docked: Bool) {
            self.mood = mood
            motion = DuckMotion(mood: mood, docked: docked, now: ProcessInfo.processInfo.systemUptime)
            super.init(frame: .zero)
            NotificationCenter.default.addObserver(self, selector: #selector(windowChanged), name: NSWindow.didChangeOcclusionStateNotification, object: nil)
        }

        required init?(coder: NSCoder) { nil }

        var now: Double { ProcessInfo.processInfo.systemUptime }
        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() { tick() }
        override func setFrameSize(_ s: NSSize) {
            super.setFrameSize(s)
            tick()
        }

        @objc private func windowChanged(_ n: Notification) {
            if n.object as? NSWindow === window { tick() }
        }

        /// Work out the current frame, and come back when the duck next moves.
        func tick() {
            timer?.invalidate()
            timer = nil
            guard let window, window.occlusionState.contains(.visible), bounds.width > room * 2 else { return }
            let still = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
            let f = motion.frame(mood: mood, now: now, w: Float(bounds.width - room * 2), h: Float(bounds.height - room * 2), left: dock?.left ?? false, still: still)
            shapes = f.shapes
            needsDisplay = true
            guard let next = f.next else { return }
            // The view owns the timer, so the timer must not own the view.
            let t = Timer(timeInterval: next, repeats: false) { [weak self] _ in MainActor.assumeIsolated { self?.tick() } }
            t.tolerance = next * 0.1
            RunLoop.main.add(t, forMode: .common)
            timer = t
        }

        override func draw(_ dirtyRect: NSRect) {
            guard let g = NSGraphicsContext.current?.cgContext else { return }
            g.translateBy(x: room, y: room)
            g.setLineCap(.round)
            g.setLineJoin(.round)
            for s in shapes {
                let p = stride(from: 0, to: s.points.count - 1, by: 2).map { CGPoint(x: CGFloat(s.points[$0]), y: CGFloat(s.points[$0 + 1])) }
                g.addLines(between: p)
                if s.closed { g.closePath() }
                g.setFillColor(Self.color(s.fill))
                g.setStrokeColor(Self.color(s.stroke))
                g.setLineWidth(CGFloat(s.width))
                g.drawPath(using: s.stroke == 0 ? .fill : s.fill == 0 ? .stroke : .fillStroke)
            }
        }

        private static func color(_ c: UInt32) -> CGColor {
            CGColor(srgbRed: CGFloat(c >> 24) / 255, green: CGFloat(c >> 16 & 0xFF) / 255, blue: CGFloat(c >> 8 & 0xFF) / 255, alpha: CGFloat(c & 0xFF) / 255)
        }
    }
}
