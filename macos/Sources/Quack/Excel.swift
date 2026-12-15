import AppKit
import SwiftUI

extension QuackError {
    /// The message to show, whichever kind of error it is.
    var text: String {
        switch self {
        case let .Locked(m), let .SourceChanged(m), let .SourceLocked(m), let .Unsupported(m), let .Failed(m): return m
        }
    }
}

/// Saving the results of an Excel sheet: pick a copy or the original, write on a
/// background queue, then show what happened. The same steps and words as the
/// Windows app.
@MainActor
final class ExcelSave: ObservableObject {
    enum Step {
        case choose
        case confirmInPlace
        case working
        case done(XlsxReport, XlsxTarget)
        case failed(QuackError)
    }

    @Published private(set) var step = Step.choose
    let fileName: String
    private weak var model: SheetModel?

    init(model: SheetModel) {
        self.model = model
        fileName = model.currentURL?.lastPathComponent ?? ""
    }

    func again() { step = .choose }
    func confirmInPlace() { step = .confirmInPlace }

    func write(_ target: XlsxTarget) {
        guard let model, let s = model.session else { return }
        step = .working
        offMain({ try s.writeXlsx(target: target) }) { [weak self] result in
            switch result {
            case let .success(report):
                self?.step = .done(report, target)
                self?.model?.wink()
            case let .failure(error):
                self?.step = .failed((error as? QuackError) ?? .Failed(message: error.localizedDescription))
            }
        }
    }

    /// Open the file again to pick up what changed, then close this window with `close`.
    func reopen() {
        if let model, let url = model.currentURL { model.open(url) }
    }
}

struct SaveResultsView: View {
    @ObservedObject var flow: ExcelSave
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            switch flow.step {
            case .choose:
                Text("Save results").font(Theme.display(22))
                Text(flow.fileName).font(Theme.text(13)).foregroundStyle(Theme.muted).lineLimit(1).truncationMode(.middle)
                SaveChoice(title: "Save to a copy of the Excel file (recommended)", note: "Your original isn't touched. The copy sits next to it, with today's date in its name.", fill: Theme.duck) {
                    flow.write(.datedCopy)
                }
                SaveChoice(title: "Write into the original file", note: "Quack makes a backup copy first.", fill: Theme.fog, action: flow.confirmInPlace)
                Spacer(minLength: 0)
                Button("Cancel", action: close).buttonStyle(Chip(font: Theme.display(15), height: 38))
            case .confirmInPlace:
                Text("Write into \(flow.fileName)?").font(Theme.display(22)).lineLimit(2)
                Text("Quack makes a backup copy of it first, next to the original. Then it writes your results into the file.")
                    .font(Theme.text(14.5)).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                HStack(spacing: 8) {
                    Button("Make a backup and write") { flow.write(.inPlace) }.buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
                    Button("Back", action: flow.again).buttonStyle(Chip(font: Theme.display(15), height: 38))
                }
            case .working:
                Spacer(minLength: 0)
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text("Saving your results…").font(Theme.xbold(15))
                }
                .frame(maxWidth: .infinity)
                Spacer(minLength: 0)
            case let .done(report, target):
                SaveReport(report: report, target: target, close: close)
            case let .failed(error):
                SaveFailure(flow: flow, error: error, close: close)
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Theme.card)
        .foregroundStyle(Theme.ink)
    }
}

private struct SaveChoice: View {
    let title: String
    let note: String
    let fill: Color
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(Theme.display(15))
                Text(note).font(Theme.text(13)).opacity(0.8)
            }
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .buttonStyle(Chip(fill: fill, height: 64, pad: 14))
    }
}

/// Where the results went, how many, and what Quack left alone.
private struct SaveReport: View {
    let report: XlsxReport
    let target: XlsxTarget
    let close: () -> Void

    private func reveal(_ path: String) {
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    }

    var body: some View {
        // Skipped results arrive grouped by kind, in a fixed order.
        let groups = Dictionary(grouping: report.skipped, by: \.group)
        let titles = report.skipped.map(\.group).reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .top, spacing: 10) {
                    DuckView(report.skipped.isEmpty ? "wink" : "happy", width: 40, height: 40)
                    Text(report.headline).font(Theme.display(20)).fixedSize(horizontal: false, vertical: true)
                }
                if report.changed > 0 || target == .datedCopy {
                    PathLine(label: target == .inPlace ? "Written into" : "Saved as", path: report.path, reveal: reveal)
                }
                if let backup = report.backup {
                    Text("Backup of the original: \(URL(fileURLWithPath: backup).lastPathComponent)").font(Theme.text(13)).foregroundStyle(Theme.muted)
                }
                if let warning = report.warning {
                    BannerView(banner: Banner(face: "worried", head: warning, body: "", warn: true)) {}
                }
                if !report.skipped.isEmpty {
                    let n = report.skipped.count
                    Text("\(n) \(n == 1 ? "cell was" : "cells were") not written").font(Theme.xbold(14.5))
                    ForEach(titles, id: \.self) { title in
                        let items = groups[title] ?? []
                        VStack(alignment: .leading, spacing: 3) {
                            Text(title).font(Theme.xbold(13.5))
                            ForEach(Array(items.prefix(6).enumerated()), id: \.offset) { _, s in
                                Text(s.line).font(Theme.text(12.5)).foregroundStyle(Theme.muted).fixedSize(horizontal: false, vertical: true)
                            }
                            if items.count > 6 { Text("and \(items.count - 6) more").font(Theme.text(12.5)).foregroundStyle(Theme.muted) }
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Theme.fog))
                    }
                }
                Button("Done", action: close).buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct PathLine: View {
    let label: String
    let path: String
    let reveal: (String) -> Void

    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 0) {
                Text(label).font(Theme.bold(12)).foregroundStyle(Theme.muted)
                Text(path).font(Theme.text(13)).lineLimit(2).truncationMode(.middle).textSelection(.enabled)
            }
            Spacer(minLength: 4)
            Button("Show in Finder") { reveal(path) }.buttonStyle(Chip(font: Theme.bold(13), height: 30, pad: 10)).fixedSize()
        }
    }
}

/// An error from saving: the message, and what to do next.
private struct SaveFailure: View {
    @ObservedObject var flow: ExcelSave
    let error: QuackError
    let close: () -> Void

    var body: some View {
        let changed: Bool = if case .SourceChanged = error { true } else { false }
        let unsupported: Bool = if case .Unsupported = error { true } else { false }
        BannerView(banner: Banner(face: "worried", head: "Couldn't save the results.", body: error.text, warn: true)) {}
        Spacer(minLength: 0)
        HStack(spacing: 8) {
            if changed {
                Button("Reopen the file") {
                    flow.reopen()
                    close()
                }
                .buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
            } else if !unsupported {
                Button("Try again", action: flow.again).buttonStyle(Chip(fill: Theme.duck, font: Theme.display(15), height: 38))
            }
            Button("Close", action: close).buttonStyle(Chip(font: Theme.display(15), height: 38))
        }
    }
}
