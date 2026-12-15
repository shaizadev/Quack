import AppKit
import SwiftUI

extension OpenProjectError {
    /// The message to show, ready as it is.
    var text: String {
        switch self {
        case let .Config(m), let .Keychain(m), let .Auth(m), let .Permission(m), let .NotFound(m),
             let .Validation(m), let .Network(m), let .Server(m), let .File(m): return m
        }
    }

    /// The fix is in Settings → OpenProject.
    var needsSettings: Bool {
        switch self {
        case .Config, .Auth, .NotFound, .Keychain: return true
        default: return false
        }
    }
}

private func openInBrowser(_ address: String) {
    if let url = URL(string: address), ["http", "https"].contains(url.scheme?.lowercased() ?? "") { NSWorkspace.shared.open(url) }
}

/// `123` shows as `#123`; a project-prefixed number (`PROJ-123`) stays as it is.
private func reference(_ displayId: String) -> String {
    displayId.allSatisfy(\.isNumber) ? "#\(displayId)" : displayId
}

// MARK: - filing a bug

/// Filing a bug from a failed row: look for one already filed under the row's ID,
/// then file it. Every OpenProject call runs on a background queue.
@MainActor
final class BugFiling: ObservableObject {
    enum Step {
        case checking
        case found([ExistingBugInfo])
        case filing
        case filed(FiledBug)
        case failed(OpenProjectError)
    }

    @Published private(set) var step = Step.checking
    let draft: BugDraftInfo
    private let sheet: String?

    init(sheet: String?, draft: BugDraftInfo) {
        self.sheet = sheet
        self.draft = draft
    }

    /// Check OpenProject for an open bug with this row's ID.
    func check() {
        step = .checking
        let (path, id) = (self.sheet, draft.rowId)
        offMain({ try openprojectFindDuplicates(sheet: path, rowId: id) }) { [weak self] result in
            switch result {
            case let .success(found): if found.isEmpty { self?.file() } else { self?.step = .found(found) }
            case let .failure(error): self?.fail(error)
            }
        }
    }

    /// File a new bug, whether or not there is one already ("File another").
    func file() {
        step = .filing
        let (path, bug) = (self.sheet, draft)
        offMain({ try openprojectFileBug(sheet: path, draft: bug) }) { [weak self] result in
            switch result {
            case let .success(bug): self?.step = .filed(bug)
            case let .failure(error): self?.fail(error)
            }
        }
    }

    private func fail(_ error: Error) {
        step = .failed((error as? OpenProjectError) ?? .Server(message: error.localizedDescription))
    }
}

struct BugView: View {
    @ObservedObject var flow: BugFiling
    let openSettings: () -> Void
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("File bug").font(Theme.display(22))
            Text("\(flow.draft.rowId)\(flow.draft.scenario.isEmpty ? "" : ": " + flow.draft.scenario)")
                .font(Theme.text(13)).foregroundStyle(Theme.muted).lineLimit(2)
            switch flow.step {
            case .checking:
                Working(text: "Checking whether \(flow.draft.rowId) is already filed…")
            case .filing:
                Working(text: "Filing the bug…")
            case let .found(bugs):
                ForEach(Array(bugs.prefix(4).enumerated()), id: \.offset) { _, b in
                    HStack(alignment: .top, spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(b.status.trimmingCharacters(in: .whitespaces).isEmpty ? "Already filed as \(reference(b.displayId))" : "Already filed as \(reference(b.displayId)) (\(b.status))").font(Theme.xbold(14.5))
                            Text(b.subject).font(Theme.text(13)).foregroundStyle(Theme.muted).lineLimit(2)
                        }
                        Spacer(minLength: 4)
                        Button("Open") { openInBrowser(b.url) }.buttonStyle(Chip(font: Theme.bold(13), height: 30, pad: 12)).fixedSize()
                    }
                    .padding(10)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Theme.fog))
                }
                Spacer(minLength: 0)
                HStack(spacing: 8) {
                    Button("File another", action: flow.file).buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
                    Button("Close", action: close).buttonStyle(Chip(font: Theme.display(15), height: 38))
                }
            case let .filed(bug):
                HStack(alignment: .top, spacing: 10) {
                    DuckView("happy", width: 40, height: 40)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Filed #\(bug.id)").font(Theme.display(20))
                        Text(bug.subject).font(Theme.text(13.5)).lineLimit(3)
                    }
                }
                if let problem = bug.attachmentError {
                    BannerView(banner: Banner(face: "worried", head: "The bug is filed, but the attachment didn't go up.", body: problem, warn: true)) {}
                }
                Spacer(minLength: 0)
                HStack(spacing: 8) {
                    Button("Open") { openInBrowser(bug.url) }.buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
                    Button("Close", action: close).buttonStyle(Chip(font: Theme.display(15), height: 38))
                }
            case let .failed(error):
                BannerView(banner: Banner(face: "worried", head: error.text, body: "", warn: true)) {}
                Spacer(minLength: 0)
                HStack(spacing: 8) {
                    if error.needsSettings {
                        Button("Open settings") {
                            openSettings()
                            close()
                        }
                        .buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
                    }
                    Button("Try again", action: flow.check).buttonStyle(Chip(fill: error.needsSettings ? Theme.fog : Theme.duck, font: Theme.display(15), height: 38))
                    Button("Close", action: close).buttonStyle(Chip(font: Theme.display(15), height: 38))
                }
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Theme.card)
        .foregroundStyle(Theme.ink)
    }
}

private struct Working: View {
    let text: String

    var body: some View {
        Spacer(minLength: 0)
        HStack(spacing: 10) {
            ProgressView().controlSize(.small)
            Text(text).font(Theme.xbold(15))
        }
        .frame(maxWidth: .infinity)
        Spacer(minLength: 0)
    }
}

// MARK: - settings

/// Settings window panes.
enum SettingsPane: String, CaseIterable, Identifiable {
    case card = "Test card", openProject = "OpenProject"
    var id: String { rawValue }
}

@MainActor
final class SettingsNav: ObservableObject {
    @Published var pane = SettingsPane.card
}

/// The settings window: a switch between the card's panel and OpenProject.
struct SettingsView: View {
    @ObservedObject var nav: SettingsNav
    @ObservedObject var card: CardSettings

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                ForEach(SettingsPane.allCases) { p in
                    let on = nav.pane == p
                    Button(p.rawValue) { nav.pane = p }
                        .buttonStyle(Chip(fill: on ? Theme.ink : Theme.fog, fg: on ? .white : Theme.ink, font: Theme.xbold(12.5), height: 30, pad: 12))
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 20)
            .padding(.top, 16)
            .frame(maxWidth: .infinity)
            .background(Theme.card)
            switch nav.pane {
            case .card: CardSettingsPanel(settings: card)
            case .openProject: OpenProjectPane()
            }
        }
    }
}

/// What the OpenProject pane edits: the settings file and the key in the Keychain.
@MainActor
final class OpenProjectForm: ObservableObject {
    @Published var baseURL = ""
    @Published var project = ""
    @Published var typeName = "Bug"
    /// A key typed here; it goes to the Keychain on Save and is never shown again.
    @Published var key = ""
    @Published private(set) var hasKey = false
    @Published private(set) var busy = false
    @Published var note: Banner?

    init() {
        if let s = try? openprojectSettings(sheet: nil) {
            baseURL = s.baseUrl
            project = s.project
            typeName = s.typeName
        }
        refreshKey()
    }

    private func refreshKey() {
        let url = baseURL
        guard !url.trimmingCharacters(in: .whitespaces).isEmpty else { hasKey = false; return }
        offMain({ try openprojectHasKey(baseUrl: url) }) { [weak self] result in
            if case let .success(has) = result { self?.hasKey = has } else { self?.hasKey = false }
        }
    }

    /// Check and save the address, project and type, and the key if one was typed.
    func save(then next: (() -> Void)? = nil) {
        guard !busy else { return }
        busy = true
        note = nil
        let (url, name, type, typed) = (baseURL, self.project, typeName, key.trimmingCharacters(in: .whitespacesAndNewlines))
        offMain({ () throws -> OpenProjectSettings in
            let saved = try openprojectSaveSettings(baseUrl: url, project: name, typeName: type, sheet: nil)
            if !typed.isEmpty { try openprojectSaveKey(baseUrl: saved.baseUrl, key: typed) }
            return saved
        }) { [weak self] result in
            guard let self else { return }
            busy = false
            switch result {
            case let .success(saved):
                baseURL = saved.baseUrl
                self.project = saved.project
                typeName = saved.typeName
                if !typed.isEmpty { key = "" }
                refreshKey()
                if let next { next() } else {
                    note = Banner(face: "happy", head: "Saved.", body: typed.isEmpty ? "" : "Your key is in the Keychain.", warn: false)
                }
            case let .failure(error):
                note = Banner(face: "worried", head: "Couldn't save.", body: Self.text(error), warn: true)
            }
        }
    }

    func removeKey() {
        guard !busy else { return }
        busy = true
        let url = baseURL
        offMain({ try openprojectRemoveKey(baseUrl: url) }) { [weak self] result in
            guard let self else { return }
            busy = false
            switch result {
            case .success:
                key = ""
                hasKey = false
                note = Banner(face: "open", head: "Key removed from the Keychain.", body: "", warn: false)
            case let .failure(error):
                note = Banner(face: "worried", head: "Couldn't remove the key.", body: Self.text(error), warn: true)
            }
        }
    }

    /// Save what is in the form, then ask OpenProject who the key belongs to.
    func test() {
        save { [weak self] in self?.runTest() }
    }

    private func runTest() {
        busy = true
        let (url, name, type) = (baseURL, self.project, typeName)
        offMain({ try openprojectTest(baseUrl: url, project: name, typeName: type) }) { [weak self] result in
            guard let self else { return }
            busy = false
            switch result {
            case let .success(name): note = Banner(face: "happy", head: "Connected as \(name)", body: "", warn: false)
            case let .failure(error): note = Banner(face: "worried", head: "Couldn't connect.", body: Self.text(error), warn: true)
            }
        }
    }

    private static func text(_ error: Error) -> String {
        (error as? OpenProjectError)?.text ?? error.localizedDescription
    }
}

struct OpenProjectPane: View {
    @StateObject private var form = OpenProjectForm()

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("File bugs from failed rows. Your API key stays in the macOS Keychain, not in a file.")
                .font(Theme.text(13)).foregroundStyle(Theme.muted).fixedSize(horizontal: false, vertical: true)
            LabeledField(label: "Address", hint: nil) { FogField(placeholder: "https://openproject.example.com", text: $form.baseURL) }
            LabeledField(label: "Project identifier", hint: "The short name in the project's address.") { FogField(placeholder: "qa-regression", text: $form.project) }
            LabeledField(label: "Type", hint: nil) { FogField(placeholder: "Bug", text: $form.typeName) }
            LabeledField(label: "API key", hint: form.hasKey ? "A key is saved in the Keychain. Type a new one to replace it." : "Make one under My account \u{2192} Access tokens.") {
                SecureField("Paste your key", text: $form.key)
                    .textFieldStyle(.plain)
                    .font(Theme.text(14.5))
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Theme.fog))
            }
            FlowLayout(spacing: 8) {
                Button("Save") { form.save() }.buttonStyle(Chip(fill: Theme.duck, font: Theme.display(14), height: 34))
                Button("Remove key", action: form.removeKey).buttonStyle(Chip(font: Theme.display(14), height: 34)).disabled(!form.hasKey)
                Button("Test connection", action: form.test).buttonStyle(Chip(font: Theme.display(14), height: 34))
            }
            .disabled(form.busy)
            if form.busy { ProgressView().controlSize(.small) }
            if let note = form.note { BannerView(banner: note) { form.note = nil } }
            Spacer(minLength: 0)
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Theme.card)
        .foregroundStyle(Theme.ink)
    }
}

private struct LabeledField<Content: View>: View {
    let label: String
    let hint: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(Theme.xbold(13))
            content
            if let hint { Text(hint).font(Theme.text(12)).foregroundStyle(Theme.muted).fixedSize(horizontal: false, vertical: true) }
        }
    }
}
