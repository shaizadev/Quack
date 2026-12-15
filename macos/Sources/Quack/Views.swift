import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct OverlayActions {
    var open: () -> Void
    var minimize: () -> Void
    var close: () -> Void
    var showMain: () -> Void
}

/// The overlay: a white card on a soft floor shadow (brand: 0 14px 0 -6px).
struct OverlayView: View {
    @ObservedObject var model: SheetModel
    let actions: OverlayActions
    @State private var dropping = false

    var body: some View {
        GeometryReader { geo in
            let layout = CardSettings.Preset.layout(for: geo.size)
            let loaded = model.session != nil && model.screen == .sheet
            let radius: CGFloat = layout == .pill ? 16 : 22
            ZStack {
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .fill(Theme.shadow)
                    .padding(.horizontal, 8)
                    .offset(y: 12)
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .fill(Theme.card)
                // The card's background moves the window; controls on it take their own clicks.
                WindowDragArea()
                    .clipShape(RoundedRectangle(cornerRadius: radius, style: .continuous))
                Group {
                    if loaded && layout == .pill {
                        PillCard(model: model, actions: actions)
                    } else if loaded && layout == .compact {
                        CompactCard(model: model, actions: actions)
                    } else {
                        VStack(alignment: .leading, spacing: 12) {
                            Header(model: model, actions: actions)
                            switch model.screen {
                            case .addCase where model.session != nil:
                                AddCaseView(model: model)
                            case .sheet where model.session != nil:
                                SheetBody(model: model, actions: actions)
                            default:
                                Welcome(model: model, actions: actions, small: layout == .pill || layout == .compact, dropping: dropping)
                            }
                        }
                        .padding(16)
                    }
                }
            }
        }
        .padding(EdgeInsets(top: 2, leading: 2, bottom: 14, trailing: 2))
        .foregroundStyle(Theme.ink)
        .onDrop(of: [.fileURL], isTargeted: $dropping) { providers in
            _ = providers.first?.loadObject(ofClass: URL.self) { url, _ in
                if let url { Task { @MainActor in model.open(url) } }
            }
            return true
        }
    }
}

/// Compact: one test case at a glance. Scenario, expected, results with their keys, a note, progress.
struct CompactCard: View {
    @ObservedObject var model: SheetModel
    let actions: OverlayActions

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 8) {
                Grip()
                Text(model.caseID).font(Theme.display(17)).lineLimit(1)
                Text("\(model.row + 1) of \(model.rowCount)").font(Theme.bold(12.5)).foregroundStyle(Theme.muted).fixedSize()
                Spacer(minLength: 0)
                IconButton(symbol: "minus", help: "Tuck into the duck (⌘M)", size: 26, action: actions.minimize)
            }
            if model.banner != nil {
                Banners(model: model)
            } else {
                VStack(alignment: .leading, spacing: 2) {
                    Text(model.headline).font(Theme.xbold(14.5)).lineLimit(2)
                    if let e = model.expected { Text("Expect: \(e)").font(Theme.text(13)).foregroundStyle(Theme.muted).lineLimit(1) }
                }
                .help(model.detailsText)
            }
            ResultButtons(model: model, letters: false)
            if model.noteColumn != nil || model.isFailing {
                HStack(spacing: 6) {
                    if let nc = model.noteColumn {
                        TextField("Add a note…", text: model.text(nc))
                            .textFieldStyle(.plain).font(Theme.text(13)).lineLimit(1)
                            .padding(.horizontal, 10).padding(.vertical, 7)
                            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Theme.fog))
                            .onSubmit { model.commit() }
                            .id(model.row)
                    }
                    if model.isFailing {
                        Button("File bug") { model.fileBug() }
                            .buttonStyle(Chip(fill: Theme.warnTint, font: Theme.xbold(12.5), height: 32, pad: 10)).fixedSize()
                            .help("File this failure in OpenProject")
                    }
                }
            }
            Spacer(minLength: 0)
            HStack(spacing: 8) {
                let bars = model.bars(max: 30)
                let now = bars.last { $0.row <= model.row }?.row
                HStack(spacing: 3) {
                    ForEach(bars, id: \.row) { row, st in
                        Capsule().fill(st == .empty ? Theme.fog : Theme.status(st).fill).frame(height: 6)
                            .overlay { if row == now { Capsule().stroke(Theme.ink, lineWidth: 2).padding(-2) } }
                            .onTapGesture { model.go(row) }
                    }
                }
                .frame(maxWidth: .infinity)
                IconButton(symbol: "chevron.left", help: "Previous (K)", size: 30, action: model.prev)
                Button(action: model.next) {
                    Image(systemName: "chevron.right").font(.system(size: 12, weight: .heavy)).frame(width: 30, height: 30)
                }
                .buttonStyle(Chip(fill: Theme.ink, fg: .white, height: 30, pad: 0)).help("Next (J)")
            }
        }
        .padding(EdgeInsets(top: 12, leading: 14, bottom: 14, trailing: 14))
    }
}

/// Pill: the ID and the results, nothing else. Hover for the scenario.
struct PillCard: View {
    @ObservedObject var model: SheetModel
    let actions: OverlayActions

    var body: some View {
        HStack(spacing: 6) {
            Text(model.caseID).font(Theme.display(15)).lineLimit(1)
            Text("\(model.row + 1)/\(model.rowCount)").font(Theme.bold(12)).foregroundStyle(Theme.muted).fixedSize()
            Spacer(minLength: 0)
            ResultButtons(model: model, letters: true)
            Button(action: model.next) {
                Image(systemName: "chevron.right").font(.system(size: 11, weight: .heavy)).frame(width: 30, height: 30)
            }
            .buttonStyle(Chip(height: 30, pad: 0)).help("Next (J)")
        }
        .padding(.leading, 12).padding(.trailing, 8)
        .frame(maxHeight: .infinity)
        .help(model.detailsText)
    }
}

/// The result column's options as buttons, filled with the status colour when picked.
/// Picking one moves on to the next test case.
struct ResultButtons: View {
    @ObservedObject var model: SheetModel
    let letters: Bool

    var body: some View {
        let opts = Array(model.resultOptions.prefix(letters ? 4 : 8))
        let current = model.currentResult
        let buttons = ForEach(Array(opts.enumerated()), id: \.offset) { i, o in
            let on = current?.caseInsensitiveCompare(o) == .orderedSame
            let st = Theme.status(statusOf(o))
            Button { model.pickResult(i) } label: {
                if letters {
                    Text(String(o.prefix(1))).frame(width: 30, height: 30)
                } else {
                    HStack(spacing: 4) {
                        Text(o).lineLimit(1).minimumScaleFactor(0.8)
                        if i < 9 { Text("\(i + 1)").font(Theme.xbold(10)).opacity(0.55) }
                    }
                    .frame(maxWidth: .infinity)
                }
            }
            .buttonStyle(Chip(fill: on ? st.fill : Theme.fog, fg: on ? st.fg : Theme.ink, font: Theme.xbold(12.5), height: letters ? 30 : 34, pad: letters ? 0 : 4))
            .help("\(o) (\(i + 1))")
        }
        if letters {
            HStack(spacing: 4) { buttons }
        } else {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 5), count: min(4, max(1, opts.count))), spacing: 5) { buttons }
        }
    }

    private func statusOf(_ o: String) -> RowStatus {
        let t = o.lowercased()
        if t.hasPrefix("pass") { return .pass }
        if t.hasPrefix("fail") { return .fail }
        if t.hasPrefix("block") { return .blocked }
        if t.hasPrefix("skip") { return .skip }
        return .other
    }
}

struct Grip: View {
    var body: some View {
        VStack(spacing: 3) {
            ForEach(0..<3, id: \.self) { _ in
                HStack(spacing: 3) { Circle().frame(width: 3, height: 3); Circle().frame(width: 3, height: 3) }
            }
        }
        .foregroundStyle(Color(hex: 0xB9B5B2))
        .accessibilityHidden(true)
    }
}

struct Header: View {
    @ObservedObject var model: SheetModel
    let actions: OverlayActions

    var body: some View {
        HStack(spacing: 8) {
            Image(nsImage: Art.image("quack-mark")).resizable().frame(width: 28, height: 28)
            if model.session != nil && (model.screen == .sheet || model.screen == .addCase) {
                Button(action: actions.open) {
                    HStack(spacing: 6) {
                        Text(model.fileName).lineLimit(1).truncationMode(.middle)
                        Image(systemName: "chevron.down").font(.system(size: 10, weight: .heavy))
                    }
                }
                .buttonStyle(Chip(font: Theme.display(15), height: 30, pad: 10))
                .help("Open another sheet (⌘O)")
            } else {
                Text("Quack").font(Theme.display(18))
            }
            Spacer(minLength: 4)
            if model.rowCount > 0 && model.screen == .sheet {
                Text("Row \(model.row + 1) of \(model.rowCount)").font(Theme.xbold(13)).fixedSize()
            }
            IconButton(symbol: "minus", help: "Minimize to the duck (⌘M)", action: actions.minimize)
            IconButton(symbol: "xmark", help: "Hide the card (the Quack window stays)", action: actions.close)
        }
    }
}

struct SheetBody: View {
    @ObservedObject var model: SheetModel
    let actions: OverlayActions

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            RowStrip(model: model)
            Banners(model: model)
            ScrollView {
                RowForm(model: model)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.trailing, 4)
            }
            .scrollIndicators(.automatic)
            FlowLayout(spacing: 8) {
                Button("Write results", action: model.save).buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38)).help("⌘S")
                Button("Back (K)", action: model.prev).buttonStyle(Chip(font: Theme.display(15), height: 38))
                Button("Next (J)", action: model.next).buttonStyle(Chip(font: Theme.display(15), height: 38))
                Button("Undo", action: model.undo).buttonStyle(Chip(font: Theme.display(15), height: 38)).help("⌘Z")
                Button("Next untouched", action: model.nextUntouched).buttonStyle(Chip(font: Theme.display(15), height: 38))
                if model.isFailing {
                    Button("File bug") { model.fileBug() }.buttonStyle(Chip(fill: Theme.warnTint, font: Theme.display(15), height: 38)).help("File this failure in OpenProject")
                }
                if model.canAddCases {
                    Button("Add test case") { model.screen = .addCase }.buttonStyle(Chip(font: Theme.display(15), height: 38))
                }
            }
        }
    }
}

/// Numbered chips, one per row, coloured by result. Up to three lines, then it scrolls.
struct RowStrip: View {
    @ObservedObject var model: SheetModel

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                FlowLayout(spacing: 4) {
                    ForEach(Array(model.statuses.enumerated()), id: \.offset) { i, st in
                        let c = Theme.status(st)
                        Button { model.go(i) } label: {
                            Text("\(i + 1)").font(Theme.bold(12)).foregroundStyle(c.fg)
                                .frame(minWidth: 30, minHeight: 26)
                                .padding(.horizontal, i >= 99 ? 4 : 0)
                                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(c.fill))
                                .overlay {
                                    if i == model.row {
                                        RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Theme.ink, lineWidth: 2).padding(-2)
                                    }
                                }
                        }
                        .buttonStyle(.plain)
                        .id(i)
                    }
                }
                .padding(4)
            }
            .frame(maxHeight: 3 * 26 + 2 * 4 + 8)
            .fixedSize(horizontal: false, vertical: true)
            .onChange(of: model.row) { _, r in withAnimation(.easeOut(duration: 0.15)) { proxy.scrollTo(r) } }
        }
    }
}

struct Banners: View {
    @ObservedObject var model: SheetModel

    var body: some View {
        if let b = model.banner {
            BannerView(banner: b) { model.banner = nil }
        } else if let b = model.openBanner {
            BannerView(banner: b) { model.openBanner = nil }
        }
    }
}

struct BannerView: View {
    let banner: Banner
    let dismiss: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            DuckView(banner.face, width: 40, height: 40)
            VStack(alignment: .leading, spacing: 0) {
                Text(banner.head).font(Theme.xbold(14.5))
                if !banner.body.isEmpty { Text(banner.body).font(Theme.text(14.5)) }
            }
            // Without a minimum the text asks for a letter per line, and the main window grows to fit that.
            .frame(minWidth: 160, maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            IconButton(symbol: "xmark", help: "Dismiss", size: 22, action: dismiss)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(banner.warn ? Theme.warnTint : Theme.fog))
    }
}

/// The current row: ID and details, then one control per editable column.
struct RowForm: View {
    @ObservedObject var model: SheetModel

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(model.fields, id: \.index) { f in
                    switch f.kind {
                    case .id:
                        Text(model.cellText(f.index)).font(Theme.display(20)).textSelection(.enabled)
                    case .info where !model.cellText(f.index).trimmingCharacters(in: .whitespaces).isEmpty:
                        (Text("\(f.name): ").font(Theme.xbold(14.5)) + Text(model.cellText(f.index)).font(Theme.text(14.5)))
                            .textSelection(.enabled)
                    default:
                        EmptyView()
                    }
                }
            }
            ForEach(model.fields, id: \.index) { f in
                FieldView(model: model, field: f)
            }
        }
        // Move on with a fresh view per row, so text fields never show another row's buffer.
        .id(model.row)
    }
}

struct FieldView: View {
    @ObservedObject var model: SheetModel
    let field: Field

    var body: some View {
        switch field.kind {
        case let .choice(options):
            VStack(alignment: .leading, spacing: 6) {
                Caption(name: field.name, hint: field.index == model.resultColumn ? "choice, keys 1 to \(min(options.count, 9))" : "choice")
                let current: String? = if case let .choice(v) = model.value(field.index) { v } else { nil }
                FlowLayout(spacing: 6) {
                    ForEach(options, id: \.self) { o in
                        let on = current?.caseInsensitiveCompare(o) == .orderedSame
                        Button(o) { model.set(field.index, on ? .empty : .choice(value: o)) }
                            .buttonStyle(Chip(fill: on ? Theme.ink : Theme.fog, fg: on ? .white : Theme.ink, font: Theme.bold(14), height: 36, pad: 12))
                    }
                }
            }
        case let .checklist(items):
            VStack(alignment: .leading, spacing: 6) {
                Caption(name: field.name, hint: "checklist")
                let ticked: [String] = if case let .checks(v) = model.value(field.index) { v } else { [] }
                LazyVGrid(columns: [GridItem(.flexible(), alignment: .leading), GridItem(.flexible(), alignment: .leading)], alignment: .leading, spacing: 4) {
                    ForEach(items, id: \.self) { item in
                        let on = ticked.contains { $0.caseInsensitiveCompare(item) == .orderedSame }
                        Tick(label: item, on: on) {
                            let next = on ? ticked.filter { $0.caseInsensitiveCompare(item) != .orderedSame } : items.filter { i in i == item || ticked.contains { $0.caseInsensitiveCompare(i) == .orderedSame } }
                            model.set(field.index, next.isEmpty ? .empty : .checks(items: next))
                        }
                    }
                }
            }
        case .text:
            VStack(alignment: .leading, spacing: 6) {
                Caption(name: field.name, hint: "text")
                TextField("", text: model.text(field.index), axis: .vertical)
                    .textFieldStyle(.plain)
                    .font(Theme.text(15))
                    .lineLimit(1...6)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Theme.fog))
                    .onSubmit { model.commit() }
            }
        case .id, .info:
            EmptyView()
        }
    }
}

struct Caption: View {
    let name: String
    let hint: String

    var body: some View {
        (Text(name).font(Theme.xbold(14.5)) + Text("  " + hint).font(Theme.bold(12.5)).foregroundColor(Theme.muted))
    }
}

struct Tick: View {
    let label: String
    let on: Bool
    let toggle: () -> Void
    @State private var hover = false

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 8) {
                ZStack {
                    RoundedRectangle(cornerRadius: 5, style: .continuous).fill(hover ? Theme.hover : Theme.fog).frame(width: 18, height: 18)
                    if on { Image(systemName: "checkmark").font(.system(size: 11, weight: .heavy)).foregroundStyle(Theme.pass) }
                }
                Text(label).font(Theme.text(14.5)).frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(minHeight: 30)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
    }
}

struct Welcome: View {
    @ObservedObject var model: SheetModel
    let actions: OverlayActions
    var small = false
    /// A file is being dragged over the card.
    var dropping = false

    var body: some View {
        VStack(spacing: 14) {
            Banners(model: model)
            Spacer(minLength: 0)
            if !small { DuckView(dropping ? "curious" : "open", width: 158, height: 150) }
            Text(small ? "No sheet open" : "Welcome to Quack").font(Theme.display(small ? 18 : 24))
            if !small { Text("Open a test sheet (CSV, Excel or ODS) and test it one row at a time. Write and edit sheets in the Quack window.")
                .font(Theme.text(14.5)).foregroundStyle(Theme.muted).multilineTextAlignment(.center) }
            HStack(spacing: 8) {
                Button("Open a sheet", action: actions.open).buttonStyle(Chip(fill: Theme.duck, font: Theme.display(16), height: 42, pad: 18)).help("⌘O")
                Button("Quack window", action: actions.showMain).buttonStyle(Chip(font: Theme.display(16), height: 42, pad: 18)).help("Write and edit sheets")
            }
            Text("or drop a sheet here").font(Theme.bold(12.5)).foregroundStyle(Theme.muted)
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity)
    }
}

/// Flat control: fog ones darken on hover, filled ones dim while pressed.
struct Chip: ButtonStyle {
    var fill: Color = Theme.fog
    var fg: Color = Theme.ink
    var font: Font = Theme.bold(14)
    var height: CGFloat = 36
    var pad: CGFloat = 14

    func makeBody(configuration: Configuration) -> some View {
        ChipBody(configuration: configuration, style: self)
    }

    private struct ChipBody: View {
        let configuration: Configuration
        let style: Chip
        @State private var hover = false
        @Environment(\.isEnabled) private var enabled

        var body: some View {
            let quiet = style.fill == Theme.fog
            let fill = quiet && (hover || configuration.isPressed) ? Theme.hover : style.fill
            configuration.label
                .font(style.font)
                .foregroundStyle(style.fg)
                .padding(.horizontal, style.pad)
                .frame(minHeight: style.height)
                .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(fill).brightness(!quiet && configuration.isPressed ? -0.08 : 0))
                .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .opacity(enabled ? 1 : 0.45)
                .onHover { hover = $0 }
        }
    }
}

struct IconButton: View {
    let symbol: String
    let help: String
    var size: CGFloat = 28
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: size * 0.4, weight: .heavy)).frame(width: size, height: size)
        }
        .buttonStyle(Chip(height: size, pad: 0))
        .help(help)
    }
}

/// Lays children out left to right, wrapping to new lines.
struct FlowLayout: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxW = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, line: CGFloat = 0, widest: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > 0 && x + sz.width > maxW {
                y += line + spacing
                x = 0
                line = 0
            }
            x += sz.width + spacing
            line = max(line, sz.height)
            widest = max(widest, x - spacing)
        }
        return CGSize(width: proposal.width ?? widest, height: y + line)
    }

    func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = b.minX, y = b.minY, line: CGFloat = 0
        for s in subviews {
            let sz = s.sizeThatFits(.unspecified)
            if x > b.minX && x + sz.width > b.maxX {
                y += line + spacing
                x = b.minX
                line = 0
            }
            s.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(sz))
            x += sz.width + spacing
            line = max(line, sz.height)
        }
    }
}

/// The minimized overlay: the duck peeking in from the screen edge, with the
/// done/total badge. Hover to see its face, click to open, drag to move.
struct DockView: View {
    @ObservedObject var model: SheetModel
    let left: Bool
    let restore: () -> Void
    @State private var hover = false

    var body: some View {
        ZStack(alignment: left ? .bottomTrailing : .bottomLeading) {
            DockDuck(mood: model.face, left: left, hover: hover, entrance: model.dockings)
            if model.rowCount > 0 {
                Text("\(model.done)/\(model.rowCount)").font(Theme.xbold(12)).foregroundStyle(Theme.ink)
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .background(Capsule().fill(Theme.duck))
                    .padding(4)
            }
            WindowDragArea(makesKey: false, onClick: restore)
        }
        .onHover { hover = $0; model.stayAwake() }
        .help("Open Quack")
    }
}
