import AppKit
import SwiftUI

/// Sheets opened or made on this Mac, newest first.
@MainActor
final class Library: ObservableObject {
    private static let key = "recentSheetsV1"
    @Published private(set) var recent: [URL]

    init() {
        recent = (UserDefaults.standard.stringArray(forKey: Self.key) ?? []).map { URL(fileURLWithPath: $0) }
    }

    func add(_ url: URL) {
        recent = [url] + recent.filter { $0.standardizedFileURL != url.standardizedFileURL }
        recent = Array(recent.prefix(30))
        save()
    }

    func remove(_ url: URL) {
        recent.removeAll { $0 == url }
        save()
    }

    private func save() {
        UserDefaults.standard.set(recent.map(\.path), forKey: Self.key)
    }
}

/// A sheet open in the main window's editor: its columns and test cases as written
/// in the file (results the overlay logs live in the session, not here).
@MainActor
final class SheetDoc: ObservableObject, Identifiable {
    enum Kind: String, CaseIterable, Identifiable {
        case id = "ID", info = "Detail", choice = "Choice", checklist = "Checklist", text = "Text"
        var id: String { rawValue }
        var help: String {
            switch self {
            case .id: return "names each test case (TC-1, TC-2…)"
            case .info: return "shown to the tester, written by you"
            case .choice: return "pick one, like Pass or Fail"
            case .checklist: return "tick several"
            case .text: return "free notes while testing"
            }
        }
        var hasOptions: Bool { self == .choice || self == .checklist }
        var filledByTester: Bool { self == .choice || self == .checklist || self == .text }
    }

    struct Column: Identifiable, Equatable {
        let id = UUID()
        var name: String
        var kind: Kind
        var options = ""
    }

    struct Row: Identifiable, Equatable {
        let id = UUID()
        var cells: [UUID: String] = [:]
    }

    let id = UUID()
    /// Where the sheet lives; nil until a new sheet is saved.
    @Published private(set) var url: URL?
    @Published var name: String
    @Published var columns: [Column] { didSet { dirty = true } }
    @Published var rows: [Row] { didSet { dirty = true } }
    @Published var dirty = false
    @Published var error: String?
    /// The workbook tab shown, and all it has; none for a CSV.
    private(set) var tab: String?
    private(set) var tabs: [String] = []

    /// Excel and ODS are read here but written only as a CSV copy.
    var readOnly: Bool { url.map { $0.pathExtension.lowercased() != "csv" } ?? false }
    var title: String { url?.deletingPathExtension().lastPathComponent ?? name }

    /// A new sheet from the template the overlay apps expect.
    init(newNamed name: String = "Test plan") {
        self.name = name
        columns = [
            Column(name: "ID", kind: .id),
            Column(name: "Scenario", kind: .info),
            Column(name: "Steps", kind: .info),
            Column(name: "Expected", kind: .info),
            Column(name: "Result", kind: .choice, options: "Pass, Fail, Blocked, Skip"),
            Column(name: "Notes", kind: .text),
        ]
        rows = [Row()]
        dirty = false
    }

    /// Read a sheet from disk.
    init(url: URL, tab: String? = nil) throws {
        let t = try readTable(path: url.path, sheet: tab)
        self.tab = t.tab
        tabs = t.tabs
        self.url = url
        name = url.deletingPathExtension().lastPathComponent
        let cols: [Column] = t.columns.map { c in
            switch c.kind {
            case .id: return Column(name: c.name, kind: .id)
            case .info: return Column(name: c.name, kind: .info)
            case .text: return Column(name: c.name, kind: .text)
            case let .choice(o): return Column(name: c.name, kind: .choice, options: o.joined(separator: ", "))
            case let .checklist(i): return Column(name: c.name, kind: .checklist, options: i.joined(separator: ", "))
            }
        }
        columns = cols
        rows = t.rows.map { r in Row(cells: Dictionary(uniqueKeysWithValues: cols.enumerated().map { ($1.id, $0 < r.count ? r[$0] : "") })) }
        dirty = false
    }

    func options(_ c: Column) -> [String] {
        c.options.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    /// Each column as wide as its longest value or its header, up to 360; longer text wraps.
    func columnWidths() -> [UUID: CGFloat] {
        func fit(_ s: String, _ font: String, _ size: CGFloat) -> CGFloat {
            (String(s.prefix(400)) as NSString).size(withAttributes: [.font: NSFont(name: "NunitoSans12ptExtraLight12pt-\(font)", size: size) ?? .systemFont(ofSize: size)]).width
        }
        return Dictionary(uniqueKeysWithValues: columns.map { c in
            // The name's field, and the kind menu next to the delete button.
            var w = max(fit(c.name, "Regular", 14.5) + 28, fit(c.kind.rawValue, "Bold", 13) + 60)
            // Room to write in a sheet that can be edited.
            if !readOnly && (c.kind == .info || c.kind == .text) { w = max(w, 140) }
            if c.kind == .checklist {
                w = max(w, options(c).reduce(4) { $0 + fit($1, "Bold", 12.5) * 1.1 + 22 })
            } else {
                // Only the longest value is measured; a tenth more covers shorter ones with wider letters.
                let longest = rows.lazy.compactMap { $0.cells[c.id] }.max { $0.utf8.count < $1.utf8.count } ?? ""
                w = max(w, fit(longest, c.kind == .id ? "ExtraBold" : "Regular", 14) * 1.1 + 24)
            }
            return (c.id, min(w.rounded(.up), 360))
        })
    }

    var idColumn: Column? { columns.first { $0.kind == .id } }

    func addRow() {
        var r = Row()
        // The next free ID now, so the editor shows what will be written.
        if let idc = idColumn {
            let n = rows.compactMap { $0.cells[idc.id] }.compactMap { v -> Int? in
                guard v.hasPrefix("TC-") else { return nil }
                return Int(v.dropFirst(3))
            }.max() ?? 0
            r.cells[idc.id] = "TC-\(n + 1)"
        }
        rows.append(r)
    }

    func addColumn() {
        columns.append(Column(name: "Column \(columns.count + 1)", kind: .info))
    }

    /// Write the sheet to `target` (a CSV with column hints) and remember it there.
    func save(to target: URL) -> Bool {
        let cols = columns.map { c -> NewColumn in
            let kind: FieldKind = switch c.kind {
            case .id: .id
            case .info: .info
            case .text: .text
            case .choice: .choice(options: options(c))
            case .checklist: .checklist(items: options(c))
            }
            return NewColumn(name: c.name, kind: kind)
        }
        let cells = rows.map { r in columns.map { r.cells[$0.id] ?? "" } }
            .filter { $0.contains { !$0.trimmingCharacters(in: .whitespaces).isEmpty } }
        do {
            try createSheet(path: target.path, columns: cols, rows: cells)
        } catch {
            self.error = Self.message(error)
            return false
        }
        url = target
        name = target.deletingPathExtension().lastPathComponent
        (tab, tabs) = (nil, [])
        error = nil
        dirty = false
        return true
    }

    static func message(_ e: Error) -> String {
        (e as? QuackError)?.text ?? e.localizedDescription
    }
}

// MARK: - main window

/// What the main window shows, and the actions it needs from the app.
@MainActor
final class MainState: ObservableObject {
    let library: Library
    let model: SheetModel
    let card: CardSettings
    @Published var doc: SheetDoc?
    @Published var tourStep: Int?
    /// Results per sheet on disk, for progress bars; the card's open sheet uses its live statuses.
    @Published private var progress: [URL: [RowStatus]] = [:]
    /// The tab last shown here, per workbook.
    private(set) var tabs: [URL: String] = [:]
    var test: (URL) -> Void = { _ in }
    var saved: (URL) -> Void = { _ in }
    var openCardSettings: () -> Void = {}

    init(library: Library, model: SheetModel, card: CardSettings) {
        self.library = library
        self.model = model
        self.card = card
        tourStep = UserDefaults.standard.bool(forKey: SheetModel.openedKey) ? nil : 0
    }

    /// The card has this file open, on the tab shown here.
    func isLive(_ url: URL) -> Bool {
        model.currentURL?.standardizedFileURL == url.standardizedFileURL && (tabs[url] == nil || tabs[url] == model.tab)
    }

    /// File a bug for a failed row of the sheet the card has open (the card holds its text).
    func fileBug(row: Int) { model.fileBug(row: row) }

    func statuses(for url: URL) -> [RowStatus] {
        if isLive(url) { return model.statuses }
        return progress[url] ?? []
    }

    /// Read each listed sheet's results again (cheap: sheets are small, nothing is written).
    func refreshProgress() {
        var p: [URL: [RowStatus]] = [:]
        for u in library.recent where !isLive(u) {
            if let st = try? sheetStatuses(path: u.path, sheet: tabs[u]) { p[u] = st }
        }
        progress = p
    }

    func newSheet() {
        guard leaveDoc() else { return }
        doc = SheetDoc()
        tourStep = nil
    }

    /// Open a sheet: `tab` of a workbook, else the tab last shown, else Quack's pick.
    func open(_ url: URL, tab: String? = nil) {
        guard tab != nil || doc?.url != url else { tourStep = nil; return }
        guard leaveDoc() else { return }
        do {
            // The tab last shown may be gone from the file by now.
            let d = try (try? SheetDoc(url: url, tab: tab ?? tabs[url])) ?? SheetDoc(url: url, tab: tab)
            doc = d
            tabs[url] = d.tab
            library.add(url)
            refreshProgress()
            tourStep = nil
            UserDefaults.standard.set(true, forKey: SheetModel.openedKey)
        } catch {
            let alert = NSAlert()
            alert.messageText = "Couldn't open \(url.lastPathComponent)."
            alert.informativeText = SheetDoc.message(error)
            if !FileManager.default.fileExists(atPath: url.path) {
                alert.informativeText = "It isn't there any more. It's taken off the list."
                library.remove(url)
            }
            alert.runModal()
        }
    }

    func chooseAndOpen() {
        Files.chooseSheet { [weak self] url in self?.open(url) }
    }

    /// Save the open sheet; a new one (or an Excel/ODS one) asks where, as CSV.
    func save(then next: ((URL) -> Void)? = nil) {
        guard let d = doc else { return }
        let write = { [weak self] (url: URL) in
            guard d.save(to: url) else { return }
            self?.library.add(url)
            UserDefaults.standard.set(true, forKey: SheetModel.openedKey)
            self?.saved(url)
            self?.refreshProgress()
            next?(url)
        }
        if let u = d.url, !d.readOnly { write(u) } else { Files.chooseNewSheet(name: d.title) { write($0) } }
    }

    /// Save if needed, then open the sheet in the floating card.
    func testInOverlay() {
        guard let d = doc else { return }
        if let u = d.url, !d.dirty { test(u) } else { save { [weak self] in self?.test($0) } }
    }

    /// Before switching away from unsaved changes: save, discard or stay.
    func leaveDoc() -> Bool {
        guard let d = doc, d.dirty else { return true }
        let alert = NSAlert()
        alert.messageText = "Save the changes to \(d.title)?"
        alert.informativeText = "If you don't, they're lost."
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Don't Save")
        alert.addButton(withTitle: "Cancel")
        switch alert.runModal() {
        case .alertFirstButtonReturn:
            if let u = d.url, !d.readOnly { return d.save(to: u) }
            save()
            return false  // a save dialog is up; stay until it's done
        case .alertSecondButtonReturn:
            d.dirty = false
            return true
        default:
            return false
        }
    }
}

struct MainView: View {
    @ObservedObject var state: MainState
    @ObservedObject var library: Library
    @State private var dropping = false

    var body: some View {
        NavigationSplitView {
            Sidebar(state: state, library: library, model: state.model)
                .navigationSplitViewColumnWidth(min: 200, ideal: 240, max: 320)
        } detail: {
            Group {
                if let step = state.tourStep {
                    TourView(step: Binding(get: { step }, set: { state.tourStep = $0 }), newSheet: state.newSheet, open: state.chooseAndOpen, done: { state.tourStep = nil })
                } else if let d = state.doc {
                    SheetEditor(doc: d, state: state, model: state.model).id(d.id)
                } else {
                    EmptyMain(state: state, dropping: dropping)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Theme.fog)
        }
        .foregroundStyle(Theme.ink)
        .onDrop(of: [.fileURL], isTargeted: $dropping) { providers in
            _ = providers.first?.loadObject(ofClass: URL.self) { url, _ in
                if let url { Task { @MainActor in state.open(url) } }
            }
            return true
        }
    }
}

struct Sidebar: View {
    @ObservedObject var state: MainState
    @ObservedObject var library: Library
    @ObservedObject var model: SheetModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(nsImage: Art.image("quack-mark")).resizable().frame(width: 26, height: 26)
                Text("Quack").font(Theme.display(20))
            }
            .padding(.horizontal, 12)
            HStack(spacing: 6) {
                Button("New sheet", action: state.newSheet).buttonStyle(Chip(fill: Theme.duck, font: Theme.display(14), height: 32, pad: 12))
                Button("Open…", action: state.chooseAndOpen).buttonStyle(Chip(font: Theme.display(14), height: 32, pad: 12))
            }
            .padding(.horizontal, 12)
            Text("Recent sheets").font(Theme.xbold(12)).foregroundStyle(Theme.muted).padding(.horizontal, 12).padding(.top, 6)
            List(library.recent, id: \.self) { url in
                Button { state.open(url) } label: {
                    let st = state.statuses(for: url)
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text(url.deletingPathExtension().lastPathComponent).font(Theme.bold(14)).lineLimit(1)
                            Spacer(minLength: 4)
                            if !st.isEmpty { Text("\(st.filter { $0 != .empty }.count)/\(st.count)").font(Theme.bold(12)).foregroundStyle(Theme.muted) }
                        }
                        ProgressStrip(statuses: st).frame(height: 5)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 3)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .listRowBackground(state.doc?.url == url ? Theme.hover.clipShape(RoundedRectangle(cornerRadius: 8)) : nil)
                .contextMenu {
                    Button("Test in the card") { state.test(url) }
                    Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
                    Button("Remove from list") { library.remove(url) }
                }
            }
            .scrollContentBackground(.hidden)
            .onAppear { state.refreshProgress() }
            if library.recent.isEmpty {
                Text("Sheets you open or make show up here.").font(Theme.text(13)).foregroundStyle(Theme.muted).padding(.horizontal, 12)
                Spacer()
            }
            Button("Take the tour") { state.tourStep = 0 }.buttonStyle(.plain).font(Theme.bold(12.5)).foregroundStyle(Theme.muted).padding(12)
        }
        .padding(.top, 8)
    }
}

struct EmptyMain: View {
    @ObservedObject var state: MainState
    /// A file is being dragged over the window.
    var dropping = false

    var body: some View {
        VStack(spacing: 14) {
            DuckView(dropping ? "curious" : "open", width: 158, height: 150)
            Text("Pick a sheet, or make one").font(Theme.display(24))
            Text("Write test cases here. Test them in the floating card, over the app you're testing.").font(Theme.text(14.5)).foregroundStyle(Theme.muted)
            HStack(spacing: 8) {
                Button("New sheet", action: state.newSheet).buttonStyle(Chip(fill: Theme.duck, font: Theme.display(16), height: 42, pad: 18))
                Button("Open a sheet", action: state.chooseAndOpen).buttonStyle(Chip(fill: .white, font: Theme.display(16), height: 42, pad: 18))
            }
            Text("or drop one here").font(Theme.bold(12.5)).foregroundStyle(Theme.muted)
        }
        .padding(40)
    }
}

/// The sheet as a grid: column setup on top, one test case per row.
struct SheetEditor: View {
    @ObservedObject var doc: SheetDoc
    @ObservedObject var state: MainState
    @ObservedObject var model: SheetModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(doc.title + (doc.dirty ? " •" : "")).font(Theme.display(24)).lineLimit(1)
                    Text(doc.url?.deletingLastPathComponent().path ?? "Not saved yet").font(Theme.text(12.5)).foregroundStyle(Theme.muted).lineLimit(1).truncationMode(.middle)
                    if doc.tabs.count > 1, let url = doc.url {
                        Picker("Tab", selection: Binding(get: { doc.tab ?? "" }, set: { if $0 != doc.tab { state.open(url, tab: $0) } })) {
                            ForEach(doc.tabs, id: \.self) { Text($0).tag($0) }
                        }
                        .pickerStyle(.menu).font(Theme.bold(12.5)).fixedSize()
                    }
                }
                Spacer()
                // Buttons keep one line; the title gives way.
                Group {
                    Button("Add test case") { doc.addRow() }.buttonStyle(Chip(fill: .white, font: Theme.display(14), height: 34))
                    Button("Add column") { doc.addColumn() }.buttonStyle(Chip(fill: .white, font: Theme.display(14), height: 34))
                    Button { state.openCardSettings() } label: { Label("Card settings", systemImage: "slider.horizontal.3") }
                        .buttonStyle(Chip(fill: .white, font: Theme.display(14), height: 34)).help("Size, fading and snapping of the test card (⌘,)")
                    Button(doc.readOnly ? "Save as CSV…" : "Save") { state.save() }.buttonStyle(Chip(fill: .white, font: Theme.display(14), height: 34)).help("⌘S")
                    Button("Test in the card") { state.testInOverlay() }.buttonStyle(Chip(fill: Theme.duck, font: Theme.display(14), height: 34)).help("Save, then open it in the floating card (⌘T)")
                }
                .lineLimit(1)
                .fixedSize()
            }
            if doc.readOnly {
                BannerView(banner: Banner(face: "open", head: "Excel and ODS sheets aren't changed here.", body: "Save as CSV to edit a copy. You can still test this one in the card.", warn: false)) {}
            }
            if let e = doc.error {
                BannerView(banner: Banner(face: "worried", head: "Couldn't save.", body: e, warn: true)) { doc.error = nil }
            }
            // Results as logged in the card, by row, when they still line up with the editor's rows.
            let results: [RowStatus] = doc.url.map { state.statuses(for: $0) } ?? []
            let aligned = results.count == doc.rows.count && !doc.dirty
            let widths = doc.columnWidths()
            if !results.isEmpty {
                HStack(spacing: 8) {
                    StatTile(label: "Passed", count: results.filter { $0 == .pass }.count, color: Theme.pass)
                    StatTile(label: "Failed", count: results.filter { $0 == .fail }.count, color: Theme.fail)
                    StatTile(label: "Blocked", count: results.filter { $0 == .blocked }.count, color: Theme.blocked)
                    StatTile(label: "To do", count: results.filter { $0 == .empty }.count, color: Theme.ink)
                }
            }
            Text("You write the Detail columns. Testers fill Choice, Checklist and Text while testing.").font(Theme.bold(12.5)).foregroundStyle(Theme.muted)
            ScrollView([.horizontal, .vertical]) {
                LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
                    Section {
                        ForEach($doc.rows) { $row in
                            let n = (doc.rows.firstIndex { $0.id == row.id } ?? 0) + 1
                            HStack(alignment: .top, spacing: 8) {
                                let st: RowStatus = aligned && n - 1 < results.count ? results[n - 1] : .empty
                                Text("\(n)").font(Theme.bold(12)).foregroundStyle(Theme.status(st).fg).frame(width: 30, height: 26).background(RoundedRectangle(cornerRadius: 7).fill(Theme.status(st).fill))
                                    .help(st == .empty ? "No result yet" : "Result: \(String(describing: st).capitalized)")
                                ForEach(doc.columns) { col in
                                    EditorCell(doc: doc, column: col, value: Binding(get: { row.cells[col.id] ?? "" }, set: { row.cells[col.id] = $0 }))
                                        .frame(width: widths[col.id], alignment: .leading)
                                        .disabled(doc.readOnly)
                                }
                                Group {
                                    if st == .fail, let u = doc.url, state.isLive(u) {
                                        Button("File bug") { state.fileBug(row: n - 1) }
                                            .buttonStyle(Chip(fill: Theme.warnTint, font: Theme.bold(12.5), height: 26, pad: 8))
                                            .help("File this failure in OpenProject")
                                    }
                                }
                                .frame(width: 76, alignment: .trailing)
                                IconButton(symbol: "xmark", help: "Delete this test case", size: 26) { doc.rows.removeAll { $0.id == row.id } }
                                    .disabled(doc.readOnly)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            Divider().overlay(Theme.fog)
                        }
                        if doc.rows.isEmpty {
                            Text("No test cases yet. Add one above.").font(Theme.text(14)).foregroundStyle(Theme.muted).padding(16)
                        }
                    } header: {
                        HStack(alignment: .top, spacing: 8) {
                            Text("#").font(Theme.xbold(13)).frame(width: 30, height: 32)
                            ForEach($doc.columns) { $col in
                                ColumnHeader(column: $col, readOnly: doc.readOnly) { doc.columns.removeAll { $0.id == col.id } }
                                    .frame(width: widths[col.id], alignment: .leading)
                                    .disabled(doc.readOnly)
                            }
                            Spacer().frame(width: 76)
                            Spacer().frame(width: 26)
                        }
                        .padding(12)
                        .background(Theme.card)
                    }
                }
                .padding(.bottom, 12)
            }
            .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Theme.card))
            .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .padding(20)
    }
}

struct ColumnHeader: View {
    @Binding var column: SheetDoc.Column
    let readOnly: Bool
    let remove: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            FogField(placeholder: "Column name", text: $column.name)
            HStack(spacing: 4) {
                Menu {
                    ForEach(SheetDoc.Kind.allCases) { k in
                        Button("\(k.rawValue): \(k.help)") {
                            column.kind = k
                            if k.hasOptions && column.options.isEmpty { column.options = k == .choice ? "Pass, Fail, Blocked, Skip" : "First check" }
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text(column.kind.rawValue)
                        Image(systemName: "chevron.down").font(.system(size: 9, weight: .heavy))
                    }
                    .frame(maxWidth: .infinity)
                }
                .menuStyle(.button)
                .menuIndicator(.hidden)
                .buttonStyle(Chip(font: Theme.bold(13), height: 30, pad: 0))
                .help(column.kind.help)
                IconButton(symbol: "xmark", help: "Delete this column", size: 30, action: remove)
            }
            if column.kind.hasOptions {
                FogField(placeholder: "Options, separated by commas", text: $column.options)
            }
        }
    }
}

struct EditorCell: View {
    @ObservedObject var doc: SheetDoc
    let column: SheetDoc.Column
    @Binding var value: String

    var body: some View {
        switch column.kind {
        case .choice:
            let opts = doc.options(column)
            Menu {
                Button("None") { value = "" }
                ForEach(opts, id: \.self) { o in Button(o) { value = o } }
            } label: {
                Text(value.isEmpty ? "—" : value).frame(maxWidth: .infinity, alignment: .leading)
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .buttonStyle(Chip(font: Theme.text(14), height: 30, pad: 10))
        case .checklist:
            let on = value.split(separator: ";").map { $0.trimmingCharacters(in: .whitespaces).lowercased() }
            FlowLayout(spacing: 4) {
                ForEach(doc.options(column), id: \.self) { item in
                    let ticked = on.contains(item.lowercased())
                    Button(item) {
                        let want = ticked ? on.filter { $0 != item.lowercased() } : on + [item.lowercased()]
                        value = doc.options(column).filter { want.contains($0.lowercased()) }.joined(separator: "; ")
                    }
                    .buttonStyle(Chip(fill: ticked ? Theme.ink : Theme.fog, fg: ticked ? .white : Theme.ink, font: Theme.bold(12.5), height: 26, pad: 8))
                }
            }
        default:
            TextField(column.kind == .id ? "ID" : column.name, text: $value, axis: .vertical)
                .textFieldStyle(.plain)
                .font(column.kind == .id ? Theme.xbold(14) : Theme.text(14))
                .lineLimit(1...)
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(column.kind.filledByTester ? Theme.fog.opacity(0.5) : .clear))
        }
    }
}

/// Results as a thin bar, in status colours; untested rows stay fog.
struct ProgressStrip: View {
    let statuses: [RowStatus]

    var body: some View {
        GeometryReader { g in
            HStack(spacing: 0) {
                ForEach([RowStatus.pass, .fail, .blocked, .skip, .other], id: \.self) { k in
                    let n = statuses.filter { $0 == k }.count
                    if n > 0 { Rectangle().fill(Theme.status(k).fill).frame(width: g.size.width * CGFloat(n) / CGFloat(max(statuses.count, 1))) }
                }
                Spacer(minLength: 0)
            }
        }
        .background(Theme.fog)
        .clipShape(Capsule())
    }
}

struct StatTile: View {
    let label: String
    let count: Int
    let color: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label).font(Theme.bold(12)).foregroundStyle(Theme.muted)
            Text("\(count)").font(Theme.display(22)).foregroundStyle(color)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Theme.card))
    }
}
