import AppKit

/// Window placement, after Oncore's OverlayGeometry. AppKit coordinates (y up).
enum Geometry {
    /// Room around the card inside its window: 2 pt each side, the floor shadow below.
    static let cardInset = NSSize(width: 4, height: 16)
    static let minCard = NSSize(width: 220, height: 48)
    static let minSize = NSSize(width: minCard.width + cardInset.width, height: minCard.height + cardInset.height)
    static let defaultSize = window(for: NSSize(width: 320, height: 236))

    /// The window size that holds a card of `card` size.
    static func window(for card: NSSize) -> NSSize {
        NSSize(width: max(card.width, minCard.width) + cardInset.width, height: max(card.height, minCard.height) + cardInset.height)
    }

    static func card(in window: NSSize) -> NSSize {
        NSSize(width: window.width - cardInset.width, height: window.height - cardInset.height)
    }
    /// How near a screen edge has to be to snap to it.
    static let snapThreshold: CGFloat = 18
    static let dockSize = NSSize(width: 72, height: 116)

    /// Each edge within `threshold` of the same edge of `screen` goes flush: sides
    /// at 0, top and bottom with an 8 pt gap. Further away, or partly off screen, stays.
    static func snapped(_ frame: NSRect, to screen: NSRect, threshold: CGFloat = snapThreshold) -> NSRect {
        var r = frame
        if abs(frame.minX - screen.minX) <= threshold { r.origin.x = screen.minX }
        else if abs(frame.maxX - screen.maxX) <= threshold { r.origin.x = screen.maxX - frame.width }
        if abs(frame.minY - (screen.minY + 8)) <= threshold { r.origin.y = screen.minY + 8 }
        else if abs(frame.maxY - (screen.maxY - 8)) <= threshold { r.origin.y = screen.maxY - frame.height - 8 }
        return r
    }

    struct Edges: OptionSet, Hashable {
        let rawValue: Int
        static let left = Edges(rawValue: 1), right = Edges(rawValue: 2), top = Edges(rawValue: 4), bottom = Edges(rawValue: 8)
    }

    /// `start` resized by dragging `edges` by (dx, dy), the opposite edges held still.
    static func resized(_ start: NSRect, edges: Edges, dx: CGFloat, dy: CGFloat, min: NSSize = minSize) -> NSRect {
        var r = start
        if edges.contains(.right) { r.size.width = max(min.width, start.width + dx) }
        if edges.contains(.left) {
            let w = max(min.width, start.width - dx)
            r.origin.x = start.maxX - w
            r.size.width = w
        }
        if edges.contains(.top) { r.size.height = max(min.height, start.height + dy) }
        if edges.contains(.bottom) {
            let h = max(min.height, start.height - dy)
            r.origin.y = start.maxY - h
            r.size.height = h
        }
        return r
    }

    /// Where the dock goes after a drag: the nearer side of `screen`, its y kept on screen.
    static func docked(_ frame: NSRect, in screen: NSRect) -> (frame: NSRect, left: Bool) {
        let left = frame.midX < screen.midX
        let x = left ? screen.minX : screen.maxX - frame.width
        let y = min(max(frame.minY, screen.minY), screen.maxY - frame.height)
        return (NSRect(x: x, y: y, width: frame.width, height: frame.height), left)
    }

    /// Checks run by `Quack --self-test` (build.sh output, no window).
    static func selfTest() -> [String] {
        var failed: [String] = []
        func check(_ ok: Bool, _ what: String) { if !ok { failed.append(what) } }
        let screen = NSRect(x: 0, y: 0, width: 1440, height: 875)
        check(snapped(NSRect(x: 6, y: 11, width: 420, height: 600), to: screen).origin == NSPoint(x: 0, y: 8), "snap left and bottom")
        check(snapped(NSRect(x: 1010, y: 260, width: 420, height: 600), to: screen).origin == NSPoint(x: 1020, y: 267), "snap right and top")
        let free = NSRect(x: 300, y: 120, width: 420, height: 600)
        check(snapped(free, to: screen) == free, "free placement stays")
        let off = NSRect(x: -200, y: 120, width: 420, height: 600)
        check(snapped(off, to: screen) == off, "offscreen on purpose stays")
        let f = NSRect(x: 100, y: 100, width: 420, height: 680)
        check(resized(f, edges: [.right, .bottom], dx: 40, dy: -30) == NSRect(x: 100, y: 70, width: 460, height: 710), "grow from bottom-right")
        check(resized(f, edges: .left, dx: 500, dy: 0) == NSRect(x: 520 - minSize.width, y: 100, width: minSize.width, height: 680), "left edge stops at min width")
        check(CardSettings.Preset.layout(for: CGSize(width: 300, height: 52)) == .pill && CardSettings.Preset.layout(for: CGSize(width: 320, height: 236)) == .compact
              && CardSettings.Preset.layout(for: CGSize(width: 380, height: 440)) == .regular && CardSettings.Preset.layout(for: CGSize(width: 440, height: 640)) == .large, "presets draw as themselves")
        check(card(in: window(for: NSSize(width: 100, height: 10))) == minCard, "card never below its minimum")
        check(resized(f, edges: .top, dx: 0, dy: -900).height == minSize.height, "top edge stops at min height")
        let d = docked(NSRect(x: 300, y: 2000, width: 72, height: 116), in: screen)
        check(d.left && d.frame.origin == NSPoint(x: 0, y: 759), "dock to the left, kept on screen")
        return failed
    }
}
