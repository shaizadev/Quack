import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// Open and save dialogs. Never modal: the overlay is a non-activating panel, so
/// Quack is usually not the active app, and panels of an inactive app hide. A modal
/// dialog could sit hidden while it blocks the overlay, which looks like a freeze.
@MainActor
enum Files {
    static let sheetTypes = ["csv", "xlsx", "xls", "ods"].compactMap { UTType(filenameExtension: $0) }

    static func chooseSheet(_ done: @escaping (URL) -> Void) {
        let p = NSOpenPanel()
        p.allowedContentTypes = sheetTypes
        p.message = "Choose a test sheet"
        present(p, done)
    }

    static func chooseNewSheet(name: String, _ done: @escaping (URL) -> Void) {
        let p = NSSavePanel()
        p.allowedContentTypes = [.commaSeparatedText]
        p.nameFieldStringValue = (name.trimmingCharacters(in: .whitespaces).isEmpty ? "Test plan" : name) + ".csv"
        p.directoryURL = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
        p.message = "Where should Quack save the new sheet? Results are written next to it."
        present(p, done)
    }

    private static func present(_ p: NSSavePanel, _ done: @escaping (URL) -> Void) {
        p.hidesOnDeactivate = false
        p.level = .modalPanel  // above the floating overlay
        NSApp.activate()
        p.begin { response in
            MainActor.assumeIsolated {
                if response == .OK, let url = p.url { done(url) }
            }
        }
        p.orderFrontRegardless()
    }
}

// MARK: - tour

/// The first-run tour, in the main window. Quack talks from a speech bubble while a
/// live demo card shows what it means: fading, trying results, sizes. Shown until a
/// sheet has been opened once; "Take the tour" brings it back.
struct TourView: View {
    @Binding var step: Int
    let newSheet: () -> Void
    let open: () -> Void
    let done: () -> Void
    @State private var demo = DemoState()

    private static let pages: [(face: String, title: String, body: String)] = [
        ("open", "Hi, I'm Quack.", "Write your test sheet in this window. Then test it in a small card that floats over the app you're testing, one test case at a time."),
        ("think", "This is your test card.", "While you test, I sit over your app and stay quiet, so you can see through me. Point at me and I come forward."),
        ("happy", "Try it.", "Pick a result with a click or the 1 to 4 keys. J and K move between test cases. After a pick I move on by myself."),
        ("wink", "Make it yours.", "Drag any edge of the card to resize it: it snaps to Pill, Compact, Regular and Large. ⌘M tucks it into the screen edge. Set how faded it gets in the Test card panel."),
        ("wink", "Your sheet stays yours.", "Results are written to a copy next to your sheet. They follow each test case's ID, so you can re-sort the sheet safely."),
        ("happy", "Let's start.", "Make a sheet here, or bring one you already have."),
    ]

    var body: some View {
        let page = Self.pages[step]
        let last = step == Self.pages.count - 1
        VStack(spacing: 22) {
            // The stage: what Quack is talking about.
            Group {
                switch step {
                case 1: FadingDemo()
                case 2: DemoCard(demo: $demo, size: .compact, opacity: 1).focusable().focusEffectDisabled().onKeyPress { demo.key($0.characters) }
                case 3: SizesDemo()
                default: Image(nsImage: Art.image(step == 0 ? "quack-hero" : "face-\(page.face)")).resizable().scaledToFit().frame(height: 170)
                }
            }
            .frame(height: 300)
            HStack(alignment: .top, spacing: 14) {
                if step != 0 {
                    Image(nsImage: Art.image("face-\(step == 2 ? demo.face : page.face)")).resizable().scaledToFit().frame(width: 76, height: 72)
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text(page.title).font(Theme.display(26))
                    Text(page.body).font(Theme.text(15)).foregroundStyle(Theme.muted).fixedSize(horizontal: false, vertical: true)
                    if step == 2 { Text(demo.say).font(Theme.xbold(13.5)).padding(.top, 2) }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Theme.card))
            }
            if last {
                HStack(spacing: 10) {
                    ChoiceCard(title: "Create a new sheet", detail: "Start from a template and write your test cases.", accent: true, action: newSheet)
                    ChoiceCard(title: "Open a sheet I have", detail: "CSV, Excel or ODS.", accent: false, action: open)
                }
            }
            HStack(spacing: 8) {
                HStack(spacing: 6) {
                    ForEach(0..<Self.pages.count, id: \.self) { i in
                        Capsule().fill(i == step ? Theme.ink : Theme.hover).frame(width: i == step ? 18 : 7, height: 7)
                    }
                }
                Button(last ? "Close the tour" : "Skip the tour", action: done).buttonStyle(.plain).font(Theme.bold(12.5)).foregroundStyle(Theme.muted).padding(.leading, 10)
                Spacer()
                if step > 0 {
                    Button("Back") { go(step - 1) }.buttonStyle(Chip(fill: .white, font: Theme.display(15), height: 38))
                }
                if !last {
                    Button("Next") { go(step + 1) }.buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .frame(maxWidth: 620)
        .padding(32)
        .id(step)
        .transition(.opacity)
        // Centred as one block: spacers inside the split view's detail column pushed the buttons out of sight.
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func go(_ s: Int) {
        withAnimation(.easeOut(duration: 0.18)) { step = s }
    }
}

/// The tour's practice sheet: three test cases, results kept only on screen.
struct DemoState {
    static let cases: [(id: String, scenario: String, expected: String)] = [
        ("TC-1", "Sign in with a saved password", "lands on the dashboard"),
        ("TC-2", "Apply promo code SAVE10", "total drops 10%"),
        ("TC-3", "Log out from the menu", "back on the sign-in page"),
    ]
    static let options = ["Pass", "Fail", "Blocked", "Skip"]
    var row = 0
    var picks: [Int: Int] = [:]
    var say = "Your turn: press 1 for Pass."

    var face: String {
        guard let last = picks[max(0, row - (picks[row] == nil ? 1 : 0))] else { return "happy" }
        return last == 1 ? "worried" : last == 0 ? "happy" : "think"
    }

    mutating func pick(_ n: Int) {
        picks[row] = picks[row] == n ? nil : n
        say = picks[row] == nil ? "Cleared. Pick again any time." : n == 1 ? "A fail. Add a note in the card to say what broke." : "\(Self.options[n]). Next one, then."
        if picks[row] != nil && row < Self.cases.count - 1 { row += 1 }
        if picks.count == Self.cases.count { say = "All three have a result. That's the whole loop." }
    }

    mutating func key(_ k: String) -> KeyPress.Result {
        switch k.lowercased() {
        case "1", "2", "3", "4": pick(Int(k)! - 1)
        case "j": row = min(row + 1, Self.cases.count - 1)
        case "k": row = max(row - 1, 0)
        default: return .ignored
        }
        return .handled
    }
}

/// A demo card in the real card's style, at a preset's size.
struct DemoCard: View {
    @Binding var demo: DemoState
    let size: CardSettings.Preset
    let opacity: Double

    var body: some View {
        let c = DemoState.cases[demo.row]
        let card = size == .pill ? CGSize(width: 300, height: 52) : CGSize(width: size.size.width, height: size == .compact ? 220 : size.size.height)
        ZStack {
            RoundedRectangle(cornerRadius: size == .pill ? 16 : 22, style: .continuous).fill(Theme.card)
                .shadow(color: Theme.shadow, radius: 0, x: 0, y: 8)
            if size == .pill {
                HStack(spacing: 6) {
                    Text(c.id).font(Theme.display(15))
                    Text("\(demo.row + 1)/3").font(Theme.bold(12)).foregroundStyle(Theme.muted)
                    Spacer()
                    ForEach(0..<4, id: \.self) { i in
                        resultButton(i, label: String(DemoState.options[i].prefix(1))).frame(width: 30)
                    }
                }
                .padding(.horizontal, 12)
            } else {
                VStack(alignment: .leading, spacing: 9) {
                    HStack(spacing: 8) {
                        Grip()
                        Text(c.id).font(Theme.display(17))
                        Text("\(demo.row + 1) of 3").font(Theme.bold(12.5)).foregroundStyle(Theme.muted)
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(c.scenario).font(Theme.xbold(14.5))
                        Text("Expect: \(c.expected)").font(Theme.text(13)).foregroundStyle(Theme.muted)
                    }
                    if size != .compact {
                        Text("1. Open the app\n2. Follow the scenario\n3. Compare with what's expected").font(Theme.text(12.5)).padding(8)
                            .frame(maxWidth: .infinity, alignment: .leading).background(RoundedRectangle(cornerRadius: 10).fill(Theme.fog))
                    }
                    HStack(spacing: 5) {
                        ForEach(0..<4, id: \.self) { i in resultButton(i, label: DemoState.options[i]) }
                    }
                    Text("Add a note…").font(Theme.text(13)).foregroundStyle(Theme.muted).padding(.horizontal, 10).padding(.vertical, 7)
                        .frame(maxWidth: .infinity, alignment: .leading).background(RoundedRectangle(cornerRadius: 10).fill(Theme.fog))
                    Spacer(minLength: 0)
                    HStack(spacing: 3) {
                        ForEach(0..<3, id: \.self) { i in
                            Capsule().fill(demo.picks[i].map { statusColor($0) } ?? Theme.fog).frame(height: 6)
                                .overlay { if i == demo.row { Capsule().stroke(Theme.ink, lineWidth: 2).padding(-2) } }
                        }
                    }
                }
                .padding(14)
            }
        }
        .frame(width: card.width, height: card.height)
        .opacity(opacity)
    }

    private func statusColor(_ i: Int) -> Color { [Theme.pass, Theme.fail, Theme.blocked, Theme.skip][i] }

    private func resultButton(_ i: Int, label: String) -> some View {
        let on = demo.picks[demo.row] == i
        return Button { withAnimation(.easeOut(duration: 0.15)) { demo.pick(i) } } label: {
            Text(label).frame(maxWidth: .infinity)
        }
        .buttonStyle(Chip(fill: on ? statusColor(i) : Theme.fog, fg: on ? .white : Theme.ink, font: Theme.xbold(12.5), height: size == .pill ? 30 : 34, pad: 2))
    }
}

/// Step 2: the card over a pretend app, fading back, then coming forward as a pointer arrives.
struct FadingDemo: View {
    @State private var demo = DemoState()

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.05)) { ctx in
            let t = ctx.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 4)
            let hovering = t > 1.8 && t < 3.6
            ZStack(alignment: .bottomTrailing) {
                PretendApp()
                DemoCard(demo: $demo, size: .compact, opacity: hovering ? 1 : 0.35)
                    .animation(.easeOut(duration: hovering ? 0.12 : 0.4), value: hovering)
                    .padding(16)
                Image(systemName: "cursorarrow").font(.system(size: 22)).foregroundStyle(Theme.ink)
                    .offset(x: hovering ? -150 : 40, y: hovering ? -120 : 30)
                    .animation(.easeInOut(duration: 0.5), value: hovering)
                Text(hovering ? "Pointer on the card: 100%" : "Quiet: 35%").font(Theme.xbold(12)).foregroundStyle(.white)
                    .padding(.horizontal, 10).padding(.vertical, 5).background(Capsule().fill(Theme.ink))
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading).padding(14)
            }
            .frame(width: 560, height: 300)
            .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
    }
}

/// Step 4: one card stepping through the sizes it snaps to, then the duck.
struct SizesDemo: View {
    @State private var demo = DemoState()
    private static let order: [CardSettings.Preset?] = [.pill, .compact, .regular, nil]

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.1)) { ctx in
            let i = Int(ctx.date.timeIntervalSinceReferenceDate / 1.6) % Self.order.count
            VStack(spacing: 10) {
                ZStack {
                    if let p = Self.order[i] {
                        DemoCard(demo: $demo, size: p, opacity: 1).scaleEffect(p == .regular ? 0.62 : 0.8)
                    } else {
                        Image(nsImage: Art.image("peek-open")).resizable().scaledToFit().frame(height: 150)
                    }
                }
                .frame(height: 260)
                .animation(.spring(duration: 0.35), value: i)
                Text(Self.order[i].map { "\($0.rawValue) · \(Int($0.size.width)) × \(Int($0.size.height))" } ?? "Tucked into the screen edge (⌘M)")
                    .font(Theme.xbold(13)).foregroundStyle(Theme.muted)
            }
        }
    }
}

/// A plain stand-in for "the app you're testing".
struct PretendApp: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack { RoundedRectangle(cornerRadius: 4).fill(Color(hex: 0x1E2A3A)).frame(width: 90, height: 12); Spacer() }
            RoundedRectangle(cornerRadius: 8).fill(.white).frame(height: 70)
            HStack(spacing: 12) {
                RoundedRectangle(cornerRadius: 8).fill(.white)
                RoundedRectangle(cornerRadius: 8).fill(Color(hex: 0x2F6FEB)).frame(width: 140)
            }
            .frame(height: 44)
            RoundedRectangle(cornerRadius: 8).fill(.white).frame(height: 70)
            Spacer()
        }
        .padding(20)
        .background(Color(hex: 0xE4E7EC))
    }
}

struct KeyHint: View {
    let keys: [String]
    let what: String

    var body: some View {
        HStack(spacing: 6) {
            ForEach(keys, id: \.self) { k in
                Text(k).font(Theme.xbold(13)).frame(minWidth: 26, minHeight: 26).padding(.horizontal, k.count > 1 ? 6 : 0)
                    .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(.white))
            }
            Text(what).font(Theme.text(14.5)).padding(.leading, 4)
        }
    }
}

/// A big choice: title and one line, duck-filled when `accent`.
struct ChoiceCard: View {
    let title: String
    let detail: String
    let accent: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(Theme.display(17))
                Text(detail).font(Theme.text(13.5)).multilineTextAlignment(.leading)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(14)
        }
        .buttonStyle(Chip(fill: accent ? Theme.duck : .white, height: 0, pad: 0))
    }
}

/// Add a test case to the open sheet: one field per detail column.
struct AddCaseView: View {
    @ObservedObject var model: SheetModel
    @State private var values: [UInt32: String] = [:]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Banners(model: model)
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text("New test case").font(Theme.display(22))
                    Text(model.caseFields.isEmpty ? "This sheet has no detail columns, so the new test case gets just its ID." : "It goes at the end of \(model.fileName), with the next free ID.")
                        .font(Theme.text(14)).foregroundStyle(Theme.muted).fixedSize(horizontal: false, vertical: true)
                    ForEach(model.caseFields, id: \.index) { f in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(f.name).font(Theme.xbold(14.5))
                            FogField(placeholder: f.name, text: Binding(get: { values[f.index] ?? "" }, set: { values[f.index] = $0 }), multiline: true)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack(spacing: 8) {
                Button("Add test case") { model.addCase(values) }.buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
                Button("Cancel") { model.screen = .sheet }.buttonStyle(Chip(font: Theme.display(15), height: 38))
            }
        }
    }
}

/// A text field in the brand's input style.
struct FogField: View {
    let placeholder: String
    @Binding var text: String
    var multiline = false
    var fill: Color = Theme.fog

    var body: some View {
        TextField(placeholder, text: $text, axis: multiline ? .vertical : .horizontal)
            .textFieldStyle(.plain)
            .font(Theme.text(14.5))
            .lineLimit(multiline ? 1...5 : 1...1)
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(fill))
    }
}
