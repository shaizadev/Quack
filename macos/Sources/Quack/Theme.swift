import AppKit
import CoreText
import SwiftUI

/// Brand bible (brand/proposal): fog, ink and one yellow duck. Flat, outline-free.
/// Same values as crates/quack-overlay/src/theme.rs.
enum Theme {
    static let card = Color.white
    static let fog = Color(hex: 0xECEBEA)
    static let hover = Color(hex: 0xDDDAD8)
    static let shadow = Color(hex: 0xD6D4D2)
    static let ink = Color(hex: 0x181617)
    static let muted = Color(hex: 0x5E5A58)
    static let duck = Color(hex: 0xFFC72C)
    static let focus = Color(hex: 0xF2711C)
    static let pass = Color(hex: 0x1F8A4C)
    static let fail = Color(hex: 0xD2401A)
    static let blocked = Color(hex: 0x6A55C9)
    static let skip = Color(hex: 0x6E6A67)
    static let warnTint = Color(hex: 0xFBE1D8)

    /// Nunito Black for headings, Nunito Sans for text (bundled, SIL OFL).
    static func display(_ size: CGFloat) -> Font { .custom("Nunito-Black", size: size) }
    static func text(_ size: CGFloat) -> Font { .custom("NunitoSans12ptExtraLight12pt-Regular", size: size) }
    static func bold(_ size: CGFloat) -> Font { .custom("NunitoSans12ptExtraLight12pt-Bold", size: size) }
    static func xbold(_ size: CGFloat) -> Font { .custom("NunitoSans12ptExtraLight12pt-ExtraBold", size: size) }

    static func registerFonts() {
        for url in Bundle.main.urls(forResourcesWithExtension: "ttf", subdirectory: "Fonts") ?? [] {
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }
    }

    /// Fill and text colour of a row chip by status.
    static func status(_ s: RowStatus) -> (fill: Color, fg: Color) {
        switch s {
        case .pass: return (pass, .white)
        case .fail: return (fail, .white)
        case .blocked: return (blocked, .white)
        case .skip: return (skip, .white)
        case .empty: return (fog, ink)
        case .other: return (duck, ink)
        }
    }
}

extension Color {
    init(hex: UInt32) {
        self.init(.sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }
}

/// The logo from brand/logo, bundled under Resources/Art. The duck is drawn by `DuckView`.
@MainActor
enum Art {
    private static var cache: [String: NSImage] = [:]

    static func image(_ name: String) -> NSImage {
        if let hit = cache[name] { return hit }
        let img = Bundle.main.url(forResource: name, withExtension: "svg", subdirectory: "Art").flatMap(NSImage.init(contentsOf:)) ?? NSImage()
        cache[name] = img
        return img
    }
}
