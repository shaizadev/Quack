import Foundation
import SwiftUI

/// A message under the header: mascot face, what happened, what it means.
struct Banner: Equatable {
    var face: String
    var head: String
    var body: String
    var warn: Bool
}

/// What the card shows.
enum Screen: Equatable {
    case welcome
    case sheet
    case addCase
}

/// One open sheet in quick mode, the same behaviour as the egui overlay's
/// (crates/quack-overlay/src/app.rs): text edits are buffered and logged when
/// you move on, everything else is logged at once.
@MainActor
final class SheetModel: ObservableObject {
    @Published var screen: Screen
    @Published private(set) var session: SheetSession?
    @Published private(set) var fields: [Field] = []
    @Published private(set) var row = 0
    @Published private(set) var statuses: [RowStatus] = []
    @Published private(set) var resultColumn: UInt32?
    /// Error or the status of the last action. Statuses go away after 4 s.
    @Published var banner: Banner?
    /// What opening the sheet found (resumed edits, no ID column...), until dismissed.
    @Published var openBanner: Banner?
    @Published private(set) var winkUntil: Date?
    /// Bumped after every logged change so views re-read cell values.
    @Published private(set) var revision = 0
    @Published private var texts: [UInt32: String] = [:]
    private var dirty = Set<UInt32>()
    private var url: URL?
    /// The workbook tab that is open; nil for a CSV.
    @Published private(set) var tab: String?
    private var bannerTimer: Timer?
    @Published private(set) var dockings = 0
    @Published private var asleep = false
    private var sleepTimer: Timer?

    /// Set once a sheet opened; until then the main window starts with the tour.
    static let openedKey = "hasOpenedSheetV1"
    /// Told about every sheet that opens, for the recent list.
    var onOpened: (URL) -> Void = { _ in }
    /// Show the window that saves an Excel sheet's results (set by the app).
    var onSaveExcel: () -> Void = {}
    /// Show the window that files a bug (set by the app).
    var onFileBug: (BugFiling) -> Void = { _ in }

    init() {
        screen = .welcome
    }

    var currentURL: URL? { url }

    var rowCount: Int { statuses.count }
    /// Test cases can be added to CSV sheets (the ones Quack makes, and plain CSV).
    var canAddCases: Bool { url?.pathExtension.lowercased() == "csv" }
    /// Excel (.xlsx) sheets get their results written into the workbook or a copy of it.
    var isExcel: Bool { url?.pathExtension.lowercased() == "xlsx" }
    /// The open sheet's result is a Fail.
    var isFailing: Bool { currentResult.map { $0.lowercased().hasPrefix("fail") } ?? false }
    /// Columns a test case is written in: ID and detail columns, not the ones testers fill.
    var caseFields: [Field] { fields.filter { if case .info = $0.kind { return true } else { return false } } }
    var fileName: String { (session?.fileName() ?? "") + (tab.map { " · \($0)" } ?? "") }
    var done: Int { statuses.filter { $0 != .empty }.count }

    /// Progress in at most `max` bars, as `quack_core::results::bars`: each bar's first row and status.
    func bars(max: Int) -> [(row: Int, status: RowStatus)] {
        let n = statuses.count, m = min(n, max)
        return (0..<m).map { i in
            let rows = statuses[(i * n / m)..<((i + 1) * n / m)]
            return (i * n / m, rows.contains(.fail) ? .fail : rows.contains(.empty) ? .empty : rows.first ?? .empty)
        }
    }

    // MARK: open

    /// Open `wanted` of a workbook; without it the tab already open, else Quack's pick.
    func open(_ target: URL, tab wanted: String? = nil) {
        commit()
        let previous = url, previousTab = tab
        let wanted = wanted ?? (previous == target ? tab : nil)
        // Drop the current session first so reopening the same sheet does not trip over our own lock.
        session = nil
        do {
            load(try SheetSession.open(path: target.path, sheet: wanted), url: target, keepRow: previous == target && wanted == previousTab)
            banner = nil
            screen = .sheet
            UserDefaults.standard.set(true, forKey: Self.openedKey)
            onOpened(target)
        } catch {
            let name = target.lastPathComponent
            if case QuackError.Locked = error {
                show(Banner(face: "confused", head: "This sheet is already open in another Quack window.", body: "Close that window, or open a different sheet.", warn: true))
            } else {
                show(Banner(face: "confused", head: "Couldn't open \(name).", body: Self.message(error), warn: true))
            }
            if let previous, let s = try? SheetSession.open(path: previous.path, sheet: previousTab) {
                load(s, url: previous, keepRow: true)
            }
        }
    }

    private func load(_ s: SheetSession, url: URL, keepRow: Bool) {
        session = s
        self.url = url
        tab = s.tab()
        fields = s.fields()
        resultColumn = s.resultColumn()
        statuses = s.statuses()
        row = keepRow ? min(row, max(0, statuses.count - 1)) : 0
        texts = [:]
        dirty = []
        openBanner = s.openNotice().map { Banner(face: $0.warn ? "worried" : "munch", head: $0.head, body: $0.body, warn: $0.warn) }
        revision += 1
    }

    // MARK: test cases

    /// Add a test case at the end of the open CSV sheet and go to it.
    func addCase(_ values: [UInt32: String]) {
        guard let url else { return }
        commit()
        let row = (0..<(fields.map { Int($0.index) }.max() ?? -1) + 1).map { values[UInt32($0)] ?? "" }
        session = nil  // release the session's lock; reopening below picks up the new row
        var failure: Error?
        do { try appendTestCase(path: url.path, values: row) } catch { failure = error }
        open(url)
        openBanner = nil
        if let failure {
            show(Banner(face: "worried", head: "Couldn't add the test case.", body: Self.message(failure), warn: true))
        } else if session != nil {
            go(rowCount - 1)
            say(Banner(face: "happy", head: "Test case added.", body: "It's row \(rowCount), at the end of your sheet.", warn: false))
        }
    }

    // MARK: cells

    func value(_ col: UInt32) -> FieldValue {
        _ = revision
        return (try? session?.value(row: UInt32(row), col: col)) ?? .empty
    }

    func cellText(_ col: UInt32) -> String {
        _ = revision
        return session?.cellText(row: UInt32(row), col: col) ?? ""
    }

    func set(_ col: UInt32, _ v: FieldValue) {
        guard let s = session else { return }
        do {
            try s.set(row: UInt32(row), col: col, value: v)
            let before = statuses
            statuses = s.statuses()
            if banner?.warn == true { banner = nil }
            revision += 1
            let streak = statuses.prefix(row + 1).reversed().prefix { $0 == .pass }.count
            if statuses != before, streak > 0, streak % 10 == 0 {
                say(Banner(face: "roll", head: "\(streak) passes in a row.", body: "", warn: false))
            }
        } catch {
            show(Banner(face: "worried", head: "Couldn't log that edit.", body: Self.message(error), warn: true))
        }
    }

    /// The text field's buffer: typed text until it is logged.
    func text(_ col: UInt32) -> Binding<String> {
        Binding(
            get: {
                if let t = self.texts[col] { return t }
                if case let .text(v) = self.value(col) { return v }
                return ""
            },
            set: {
                self.texts[col] = $0
                self.dirty.insert(col)
            }
        )
    }

    /// Log the typed text of the current row.
    func commit() {
        for c in dirty {
            let t = texts[c] ?? ""
            set(c, t.isEmpty ? .empty : .text(value: t))
        }
        dirty.removeAll()
    }

    // MARK: the current test case, for the small cards

    private func cell(_ c: UInt32) -> String { cellText(c).trimmingCharacters(in: .whitespacesAndNewlines) }

    var caseID: String {
        fields.first { if case .id = $0.kind { return true } else { return false } }.map { cell($0.index) }.flatMap { $0.isEmpty ? nil : $0 } ?? "Test case \(row + 1)"
    }

    private var infoFields: [Field] { fields.filter { if case .info = $0.kind { return true } else { return false } } }
    private func isExpected(_ f: Field) -> Bool { f.name.lowercased().hasPrefix("expected") }

    /// The first detail that isn't the expected result: usually the scenario.
    var headline: String {
        infoFields.first { !isExpected($0) && !cell($0.index).isEmpty }.map { cell($0.index) } ?? caseID
    }

    var expected: String? {
        infoFields.first(where: isExpected).map { cell($0.index) }.flatMap { $0.isEmpty ? nil : $0 }
    }

    /// Every detail, for the small cards' hover text.
    var detailsText: String {
        infoFields.map { "\($0.name): \(cell($0.index))" }.filter { !$0.hasSuffix(": ") }.joined(separator: "\n")
    }

    var resultOptions: [String] {
        guard let rc = resultColumn, let f = fields.first(where: { $0.index == rc }), case let .choice(o) = f.kind else { return [] }
        return o
    }

    var currentResult: String? {
        guard let rc = resultColumn, case let .choice(v) = value(rc) else { return nil }
        return v
    }

    /// The first text column: where the small cards take a note.
    var noteColumn: UInt32? {
        fields.first { if case .text = $0.kind { return true } else { return false } }?.index
    }

    /// Pick result option `n` (number key or small-card button). Picking moves on to the next
    /// test case after a beat, so the colour is seen; picking the same one again clears it.
    func pickResult(_ n: Int) {
        guard let rc = resultColumn, n < resultOptions.count else { return }
        commit()
        let o = resultOptions[n]
        let clearing = currentResult?.caseInsensitiveCompare(o) == .orderedSame
        set(rc, clearing ? .empty : .choice(value: o))
        guard !clearing, row < rowCount - 1 else { return }
        let from = row
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { [weak self] in
            if self?.row == from { self?.next() }
        }
    }

    // MARK: actions

    func go(_ r: Int) {
        commit()
        guard rowCount > 0 else { return }
        row = min(max(0, r), rowCount - 1)
        texts = [:]
    }

    func next() { go(row + 1) }
    func prev() { go(row - 1) }

    func nextUntouched() {
        commit()
        if let r = session?.nextUntouched(current: UInt32(row)) {
            go(Int(r))
        } else {
            say(Banner(face: "open", head: "No untouched rows left.", body: "Every row has a result or an edit.", warn: false))
        }
    }

    func undo() {
        guard let s = session else { return }
        dirty.removeAll()
        texts = [:]
        do {
            if let r = try s.undo() {
                row = Int(r)
                statuses = s.statuses()
                banner = nil
                revision += 1
            } else {
                say(Banner(face: "open", head: "Nothing to undo.", body: "No edits are logged yet.", warn: false))
            }
        } catch {
            show(Banner(face: "worried", head: "Couldn't undo.", body: Self.message(error), warn: true))
        }
    }

    func save() {
        commit()
        guard let s = session else { return }
        // Excel: the tester picks a copy or the original; a window does the rest.
        if isExcel {
            onSaveExcel()
            return
        }
        do {
            let name = try s.writeResults()
            wink()
            let left = resultColumn == nil ? 0 : rowCount - done
            let untested = left == 0 ? "" : left == 1 ? " 1 row has no result yet." : " \(left) rows have no result yet."
            let ext = url?.pathExtension.lowercased() ?? ""
            if ext == "xls" || ext == "ods" {
                // Results can't go into these files; say so until it is read.
                show(Banner(face: "nudge", head: "Results written.", body: "Saved as \(name), next to your sheet.\(untested) Save as .xlsx or CSV to write results back.", warn: false))
            } else {
                say(Banner(face: left == 0 ? "wink" : "nudge", head: "Results written.", body: "Saved as \(name), next to your sheet.\(untested)", warn: false))
            }
        } catch {
            show(Banner(face: "worried", head: "Couldn't write results.", body: Self.message(error), warn: true))
        }
    }

    /// The duck winks, long enough for the longest wink, the bow.
    func wink() {
        winkUntil = Date().addingTimeInterval(3)
        DispatchQueue.main.asyncAfter(deadline: .now() + 3.05) { [weak self] in
            if let w = self?.winkUntil, w <= Date() { self?.winkUntil = nil }
        }
    }

    /// File a bug for a failed row (the card's current one unless `row` says which).
    func fileBug(row: Int? = nil) {
        commit()
        guard let s = session else { return }
        let r = row ?? self.row
        guard r >= 0, r < rowCount else { return }
        let filing = BugFiling(sheet: url?.path, draft: s.bugDraft(row: UInt32(r)))
        onFileBug(filing)
        filing.check()
    }

    // MARK: banners

    /// A status that goes away after 4 seconds.
    func say(_ b: Banner) {
        show(b)
        bannerTimer = Timer.scheduledTimer(withTimeInterval: 4, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                if self?.banner == b { self?.banner = nil }
            }
        }
    }

    private func show(_ b: Banner) {
        bannerTimer?.invalidate()
        banner = b
    }

    // MARK: the docked duck

    /// The card was just minimized to the duck.
    func docked() {
        dockings += 1
        stayAwake()
    }

    func undocked() { sleepTimer?.invalidate() }

    /// Five quiet minutes at the screen edge and the duck dozes off, as in the egui overlay.
    func stayAwake() {
        if asleep { asleep = false }
        sleepTimer?.invalidate()
        sleepTimer = Timer.scheduledTimer(withTimeInterval: 300, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated { self?.asleep = true }
        }
    }

    /// The dock's face: wink after writing, worried on a fail, happy when all passed, asleep when left alone.
    var face: String {
        if let w = winkUntil, w > Date() { return "wink" }
        if statuses.contains(.fail) { return "worried" }
        if !statuses.isEmpty && statuses.allSatisfy({ $0 == .pass }) { return "happy" }
        return asleep ? "sleep" : "open"
    }

    private static func message(_ e: Error) -> String {
        (e as? QuackError)?.text ?? e.localizedDescription
    }
}
