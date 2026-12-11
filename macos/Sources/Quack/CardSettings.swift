import AppKit
import SwiftUI

/// How the test card looks and behaves; set in the main window's "Test card"
/// panel, kept in UserDefaults.
@MainActor
final class CardSettings: ObservableObject {
    enum Preset: String, CaseIterable, Identifiable {
        case pill = "Pill", compact = "Compact", regular = "Regular", large = "Large"
        var id: String { rawValue }
        /// The card's own size; the window adds `Geometry.cardInset` for its shadow.
        var size: NSSize {
            switch self {
            case .pill: return NSSize(width: 300, height: 52)
            case .compact: return NSSize(width: 320, height: 236)
            case .regular: return NSSize(width: 380, height: 440)
            case .large: return NSSize(width: 440, height: 640)
            }
        }
        /// The preset a card of `size` is drawn as (it shows more as it grows).
        static func layout(for size: CGSize) -> Preset {
            if size.height < 110 { return .pill }
            if size.height < 330 || size.width < 300 { return .compact }
            return size.height < 560 ? .regular : .large
        }
    }

    private let d = UserDefaults.standard
    @Published var idleOpacity: Double { didSet { d.set(idleOpacity, forKey: "cardIdleOpacity") } }
    /// Fade to `idleOpacity` when the pointer is elsewhere; off = always fully shown.
    @Published var fadeWhenIdle: Bool { didSet { d.set(fadeWhenIdle, forKey: "cardFade") } }
    /// While faded, clicks go to the app underneath until the pointer reaches the card's top strip.
    @Published var clickThrough: Bool { didSet { d.set(clickThrough, forKey: "cardClickThrough") } }
    @Published var snapToEdges: Bool { didSet { d.set(snapToEdges, forKey: "cardSnap") } }
    @Published var sizePerSheet: Bool { didSet { d.set(sizePerSheet, forKey: "cardSizePerSheet") } }
    /// The card's current size, mirrored from the panel so the panel's W and H fields show it.
    @Published var cardSize: NSSize = Preset.compact.size
    /// Asks the app to resize the card (from a preset or the W and H fields).
    var resize: (NSSize) -> Void = { _ in }

    init() {
        d.register(defaults: ["cardIdleOpacity": 0.35, "cardFade": true, "cardClickThrough": false, "cardSnap": true, "cardSizePerSheet": true])
        idleOpacity = d.double(forKey: "cardIdleOpacity")
        fadeWhenIdle = d.bool(forKey: "cardFade")
        clickThrough = d.bool(forKey: "cardClickThrough")
        snapToEdges = d.bool(forKey: "cardSnap")
        sizePerSheet = d.bool(forKey: "cardSizePerSheet")
    }

    // Card size per sheet path, so a long checklist sheet can keep a bigger card.
    func savedSize(for url: URL) -> NSSize? {
        guard sizePerSheet, let s = (d.dictionary(forKey: "cardSizeBySheet") as? [String: String])?[url.path] else { return nil }
        let z = NSSizeFromString(s)
        return z.width >= Geometry.minCard.width && z.height >= Geometry.minCard.height ? z : nil
    }

    func saveSize(_ size: NSSize, for url: URL) {
        guard sizePerSheet else { return }
        var all = (d.dictionary(forKey: "cardSizeBySheet") as? [String: String]) ?? [:]
        all[url.path] = NSStringFromSize(size)
        d.set(all, forKey: "cardSizeBySheet")
    }
}

/// The main window's "Test card" panel.
struct CardSettingsPanel: View {
    @ObservedObject var settings: CardSettings

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            CardPreview(settings: settings)
            VStack(alignment: .leading, spacing: 8) {
                Text("Size").font(Theme.xbold(13))
                HStack(spacing: 3) {
                    ForEach(CardSettings.Preset.allCases) { p in
                        let on = CardSettings.Preset.layout(for: settings.cardSize) == p && abs(settings.cardSize.height - p.size.height) < 1 && abs(settings.cardSize.width - p.size.width) < 1
                        Button(p.rawValue) { settings.resize(p.size) }
                            .buttonStyle(Chip(fill: on ? Theme.ink : Theme.fog, fg: on ? .white : Theme.ink, font: Theme.xbold(12), height: 30, pad: 8))
                    }
                }
                HStack(spacing: 8) {
                    SizeField(label: "W", value: settings.cardSize.width) { settings.resize(NSSize(width: $0, height: settings.cardSize.height)) }
                    SizeField(label: "H", value: settings.cardSize.height) { settings.resize(NSSize(width: settings.cardSize.width, height: $0)) }
                }
                Text("Or drag any edge of the card. 220 × 48 at the smallest.").font(Theme.text(12)).foregroundStyle(Theme.muted)
            }
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Idle opacity").font(Theme.xbold(13))
                    Spacer()
                    Text("\(Int((settings.idleOpacity * 100).rounded()))%").font(Theme.xbold(13))
                }
                Slider(value: $settings.idleOpacity, in: 0.15...0.9, step: 0.05).tint(Theme.ink).disabled(!settings.fadeWhenIdle)
            }
            VStack(alignment: .leading, spacing: 10) {
                Toggle("Fade when not in use", isOn: $settings.fadeWhenIdle)
                Toggle("Clicks pass through while faded", isOn: $settings.clickThrough).disabled(!settings.fadeWhenIdle)
                Toggle("Snap to screen edges", isOn: $settings.snapToEdges)
                Toggle("Remember size per sheet", isOn: $settings.sizePerSheet)
            }
            .toggleStyle(.switch)
            .controlSize(.small)
            .font(Theme.text(13.5))
            .tint(Theme.ink)
            Spacer(minLength: 0)
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Theme.card)
        .foregroundStyle(Theme.ink)
    }
}

private struct SizeField: View {
    let label: String
    let value: CGFloat
    let commit: (CGFloat) -> Void
    @State private var text = ""

    var body: some View {
        HStack(spacing: 6) {
            Text(label).font(Theme.xbold(12.5)).foregroundStyle(Theme.muted)
            TextField(label, text: $text).textFieldStyle(.plain).font(Theme.text(13.5))
                .onSubmit { if let v = Double(text) { commit(CGFloat(v)) } }
        }
        .padding(.horizontal, 10).padding(.vertical, 7)
        .background(RoundedRectangle(cornerRadius: 10).fill(Theme.fog))
        .onAppear { text = "\(Int(value))" }
        .onChange(of: value) { _, v in text = "\(Int(v))" }
    }
}

/// A small picture of the card over an app, at the chosen idle opacity.
private struct CardPreview: View {
    @ObservedObject var settings: CardSettings

    var body: some View {
        let s = settings.cardSize
        let scale = min(120 / max(s.width, 1), 84 / max(s.height, 1))
        ZStack(alignment: .bottomTrailing) {
            RoundedRectangle(cornerRadius: 14).fill(Theme.fog)
            VStack(alignment: .leading, spacing: 6) {
                RoundedRectangle(cornerRadius: 3).fill(Theme.hover).frame(width: 90, height: 8)
                RoundedRectangle(cornerRadius: 5).fill(.white).frame(height: 26)
                RoundedRectangle(cornerRadius: 5).fill(.white).frame(width: 120, height: 18)
                Spacer()
            }
            .padding(12)
            RoundedRectangle(cornerRadius: 8).fill(.white)
                .frame(width: s.width * scale, height: s.height * scale)
                .shadow(color: Theme.shadow, radius: 0, x: 0, y: 3)
                .opacity(settings.fadeWhenIdle ? settings.idleOpacity : 1)
                .padding(10)
            Text(settings.fadeWhenIdle ? "Preview · idle" : "Preview").font(Theme.bold(11)).foregroundStyle(Theme.muted)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading).padding(10)
        }
        .frame(height: 118)
    }
}
