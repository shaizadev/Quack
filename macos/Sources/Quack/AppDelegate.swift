import AppKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let model = SheetModel()
    let library = Library()
    let cardSettings = CardSettings()
    private lazy var mainState = MainState(library: library, model: model, card: cardSettings)
    private var fadeTimer: Timer?
    /// When the card was last in use (pointer on it, typing); it fades 600 ms after.
    private var lastAwake = Date()
    private var mainWindow: NSWindow!
    private var settingsWindow: NSWindow?
    private let settingsNav = SettingsNav()
    /// The window for saving Excel results or filing a bug; one at a time.
    private var popup: NSWindow?
    private var panel: OverlayPanel!
    private var dock: OverlayPanel!
    private var dockLeft = false
    private var snapTimer: Timer?
    private var keyMonitor: Any?
    private var pendingOpen: URL?
    // V2: the card's default dropped to Compact, so earlier big frames are not restored.
    private let frameKey = "overlayFrameV2"
    private let dockKey = "dockFrameV1"

    func applicationDidFinishLaunching(_ notification: Notification) {
        Theme.registerFonts()
        NSApp.mainMenu = makeMenu()
        let actions = OverlayActions(open: { [weak self] in self?.chooseFile() }, minimize: { [weak self] in self?.minimize() },
                                     close: { [weak self] in self?.hideCard() }, showMain: { [weak self] in self?.showMain() })
        panel = OverlayPanel(size: Geometry.defaultSize)
        panel.delegate = self
        panel.setContent(FirstClickHostingView(rootView: OverlayView(model: model, actions: actions)), resizable: true)
        restoreFrame()

        dock = OverlayPanel(size: Geometry.dockSize)
        dock.minSize = Geometry.dockSize
        dock.delegate = self
        dockLeft = UserDefaults.standard.bool(forKey: dockKey + ".left")
        setDockContent()

        makeMainWindow()
        model.onOpened = { [weak self] url in
            guard let self else { return }
            self.library.add(url)
            if let size = self.cardSettings.savedSize(for: url) { self.resizeCard(size) }
        }
        model.onSaveExcel = { [weak self] in
            guard let self else { return }
            self.showPopup("Save results", size: NSSize(width: 460, height: 440), SaveResultsView(flow: ExcelSave(model: self.model)) { [weak self] in self?.popup?.close() })
        }
        model.onFileBug = { [weak self] flow in
            guard let self else { return }
            self.showPopup("File bug", size: NSSize(width: 460, height: 340), BugView(flow: flow, openSettings: { [weak self] in self?.showOpenProjectSettings() }) { [weak self] in self?.popup?.close() })
        }
        cardSettings.resize = { [weak self] size in self?.resizeCard(size) }
        cardSettings.cardSize = Geometry.card(in: panel.frame.size)
        fadeTimer = Timer.scheduledTimer(withTimeInterval: 0.08, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tickFade() }
        }
        mainState.test = { [weak self] url in self?.test(url) }
        mainState.openCardSettings = { [weak self] in self?.showCardSettings() }
        // A sheet saved in the editor while the card has it open: show the card the new version.
        mainState.saved = { [weak self] url in
            guard let self, self.model.currentURL?.standardizedFileURL == url.standardizedFileURL else { return }
            self.model.open(url)
        }

        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] e in
            MainActor.assumeIsolated { self?.handleKey(e) ?? e }
        }
        // A sheet path argument; flags and their values (`-key value` defaults) are not files.
        let arg = CommandLine.arguments.dropFirst().first { !$0.hasPrefix("-") && FileManager.default.fileExists(atPath: $0) }
        let sheetArg = pendingOpen ?? arg.map { URL(fileURLWithPath: $0) }
        pendingOpen = nil
        // Opened with a sheet: straight to the card. Otherwise the main window.
        if let url = sheetArg {
            model.open(url)
            // Same flag as the egui overlay: start as the docked duck.
            if CommandLine.arguments.contains("--start-minimized") { minimize() } else { panel.orderFrontRegardless() }
        } else {
            showMain()
        }
    }

    private func makeMainWindow() {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1120, height: 740), styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        w.title = "Quack"
        w.titlebarAppearsTransparent = true
        w.minSize = NSSize(width: 760, height: 520)
        w.collectionBehavior = [.fullScreenPrimary]
        w.isReleasedWhenClosed = false
        // The brand is light only (fog, ink, duck); a dark sidebar would hide its text.
        w.appearance = NSAppearance(named: .aqua)
        w.delegate = self
        let host = NSHostingView(rootView: MainView(state: mainState, library: library))
        // The window's size is the user's; SwiftUI must not grow it to fit a long sheet.
        host.sizingOptions = []
        w.contentView = host
        w.center()
        w.setFrameAutosaveName("QuackMainWindow")
        if let v = (w.screen ?? NSScreen.main)?.visibleFrame, !v.contains(w.frame) {
            w.setFrame(w.frame.intersection(v).width >= w.minSize.width ? w.frame.intersection(v) : NSRect(x: v.midX - 560, y: v.midY - 370, width: min(1120, v.width), height: min(740, v.height)), display: false)
        }
        mainWindow = w
    }


    /// The settings (the test card's, and OpenProject), in a window of their own so the sheet keeps the main window's width.
    func showCardSettings() {
        showSettings(.card)
    }

    func showOpenProjectSettings() {
        showSettings(.openProject)
    }

    private func showSettings(_ pane: SettingsPane) {
        settingsNav.pane = pane
        if settingsWindow == nil {
            let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 360, height: 620), styleMask: [.titled, .closable], backing: .buffered, defer: false)
            w.title = "Settings"
            w.appearance = NSAppearance(named: .aqua)
            w.isReleasedWhenClosed = false
            let host = NSHostingView(rootView: SettingsView(nav: settingsNav, card: cardSettings))
            host.sizingOptions = []
            w.contentView = host
            w.center()
            w.setFrameAutosaveName("QuackSettings")
            settingsWindow = w
        }
        settingsWindow?.orderFrontRegardless()
        settingsWindow?.makeKey()
        NSApp.activate()
    }

    /// A small window above the card (a normal one could hide behind it).
    private func showPopup<V: View>(_ title: String, size: NSSize, _ content: V) {
        popup?.close()
        let w = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        w.title = title
        w.appearance = NSAppearance(named: .aqua)
        w.isReleasedWhenClosed = false
        w.level = .floating
        let host = NSHostingView(rootView: content)
        host.sizingOptions = []
        w.contentView = host
        w.center()
        popup = w
        w.orderFrontRegardless()
        w.makeKey()
        NSApp.activate()
    }

    func showMain() {
        // Quack is often not the active app (the card never activates it), and macOS may
        // refuse to activate it: order the window in regardless, then ask for focus.
        mainWindow.orderFrontRegardless()
        mainWindow.makeKey()
        NSApp.activate()
    }

    /// Open `url` in the floating card, over whatever is being tested.
    private func test(_ url: URL) {
        model.open(url, tab: mainState.tabs[url])
        restore()
    }

    private func hideCard() {
        model.commit()
        panel.orderOut(nil)
        dock.orderOut(nil)
        model.undocked()
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        sender !== mainWindow || mainState.leaveDoc()
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        mainState.leaveDoc() ? .terminateNow : .terminateCancel
    }

    /// Finder "Open With", or a sheet dropped on the Dock icon.
    func application(_ application: NSApplication, open urls: [URL]) {
        guard let url = urls.first else { return }
        guard panel != nil else { pendingOpen = url; return }
        test(url)
    }

    /// Clicking the Dock icon brings the main window back.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showMain()
        return false
    }

    func applicationWillTerminate(_ notification: Notification) {
        model.commit()
        saveFrame()
    }

    // MARK: keyboard

    /// Same keys as the egui overlay: J/K move, 1-9 set the result, ⌘Z undo, ⌘S write.
    /// While a text field has focus, plain keys and ⌘Z belong to the field.
    private func handleKey(_ e: NSEvent) -> NSEvent? {
        guard e.window === panel else { return e }
        let typing = panel.firstResponder is NSTextView
        let key = e.charactersIgnoringModifiers?.lowercased() ?? ""
        let mods = e.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if mods == .command {
            switch key {
            case "m": minimize(); return nil
            case "o": chooseFile(); return nil
            case "s": model.save(); return nil
            case "q": NSApp.terminate(nil); return nil
            case "w": hideCard(); return nil
            case "z" where !typing: model.undo(); return nil
            // The panel works while another app is active, when the menu bar's key
            // equivalents do not reach us: route editing keys to the text field.
            case "z": return send(Selector(("undo:")))
            case "x": return send(#selector(NSText.cut(_:)))
            case "c": return send(#selector(NSText.copy(_:)))
            case "v": return send(#selector(NSText.paste(_:)))
            case "a": return send(#selector(NSText.selectAll(_:)))
            default: return e
            }
        }
        guard mods.isEmpty || mods == .numericPad, !typing, model.session != nil, model.screen == .sheet else { return e }
        switch key {
        case "j": model.next(); return nil
        case "k": model.prev(); return nil
        case "1", "2", "3", "4", "5", "6", "7", "8", "9": model.pickResult(Int(key)! - 1); return nil
        case "\u{1b}": panel.makeFirstResponder(nil); return nil
        default: return e
        }
    }

    private func send(_ action: Selector) -> NSEvent? {
        NSApp.sendAction(action, to: nil, from: nil)
        return nil
    }

    // MARK: window

    func windowDidMove(_ notification: Notification) {
        guard let w = notification.object as? NSWindow, w === panel || w === dock else { return }
        if w === panel { saveFrame() }
        scheduleSnap(w)
    }

    func windowDidResize(_ notification: Notification) {
        guard notification.object as? NSWindow === panel else { return }
        saveFrame()
        let card = Geometry.card(in: panel.frame.size)
        cardSettings.cardSize = card
        if let u = model.currentURL { cardSettings.saveSize(card, for: u) }
    }

    /// Resize the card to `card` (its own size), keeping its top-left corner where it is.
    private func resizeCard(_ card: NSSize) {
        let size = Geometry.window(for: card)
        var f = panel.frame
        f.origin.y += f.height - size.height
        f.size = size
        panel.setFrame(f, display: true, animate: panel.isVisible)
    }

    /// The card is quiet (idle opacity) unless the pointer is on it, a field has focus, or
    /// it was in use under 600 ms ago. With click-through, a quiet card lets clicks pass
    /// to the app below until the pointer reaches its top strip.
    private func tickFade() {
        guard panel.isVisible else { return }
        let s = cardSettings
        let quietAllowed = s.fadeWhenIdle && model.session != nil && model.screen == .sheet
        let mouse = NSEvent.mouseLocation
        let f = panel.frame
        let inside = f.insetBy(dx: -2, dy: -2).contains(mouse)
        let topStrip = NSRect(x: f.minX, y: f.maxY - 44, width: f.width, height: 44).contains(mouse)
        let typing = panel.firstResponder is NSTextView
        let shownBefore = panel.ignoresMouseEvents == false && panel.alphaValue > CGFloat(s.idleOpacity) + 0.01
        let awake = !quietAllowed || typing || (inside && (!s.clickThrough || shownBefore || topStrip))
        if awake { lastAwake = Date() }
        let shown = Date().timeIntervalSince(lastAwake) < 0.6
        let target = CGFloat(shown ? 1 : s.idleOpacity)
        if abs(panel.alphaValue - target) > 0.005 {
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = shown ? 0.12 : 0.4
                panel.animator().alphaValue = target
            }
        }
        panel.ignoresMouseEvents = s.clickThrough && quietAllowed && !shown
    }

    /// After a move settles (mouse up), snap: the overlay to near screen edges, the dock to a side.
    private func scheduleSnap(_ w: NSWindow) {
        snapTimer?.invalidate()
        snapTimer = Timer.scheduledTimer(withTimeInterval: 0.15, repeats: false) { [weak self, weak w] _ in
            MainActor.assumeIsolated {
                guard let self, let w else { return }
                if NSEvent.pressedMouseButtons != 0 { self.scheduleSnap(w); return }
                guard let area = w.screen?.visibleFrame else { return }
                if w === self.panel && !self.cardSettings.snapToEdges { return }
                if w === self.dock {
                    let d = Geometry.docked(w.frame, in: area)
                    if d.left != self.dockLeft { self.dockLeft = d.left; self.setDockContent() }
                    if d.frame != w.frame { w.setFrame(d.frame, display: true, animate: true) }
                    UserDefaults.standard.set(NSStringFromRect(d.frame), forKey: self.dockKey)
                    UserDefaults.standard.set(d.left, forKey: self.dockKey + ".left")
                } else {
                    let f = Geometry.snapped(w.frame, to: area)
                    if f != w.frame { w.setFrame(f, display: true, animate: true) }
                }
            }
        }
    }

    private func saveFrame() {
        UserDefaults.standard.set(NSStringFromRect(panel.frame), forKey: frameKey)
    }

    /// The saved frame if it is still on a connected screen, else top right of the main screen.
    private func restoreFrame() {
        if let s = UserDefaults.standard.string(forKey: frameKey) {
            let r = NSRectFromString(s)
            if r.width >= Geometry.minSize.width, r.height >= Geometry.minSize.height, NSScreen.screens.contains(where: { $0.visibleFrame.intersects(r) }) {
                panel.setFrame(r, display: false)
                return
            }
        }
        if let v = NSScreen.main?.visibleFrame {
            panel.setFrame(NSRect(x: v.maxX - Geometry.defaultSize.width - 40, y: v.maxY - Geometry.defaultSize.height - 40, width: Geometry.defaultSize.width, height: Geometry.defaultSize.height), display: false)
        }
    }

    private func setDockContent() {
        dock.setContent(FirstClickHostingView(rootView: DockView(model: model, left: dockLeft, restore: { [weak self] in self?.restore() })), resizable: false)
    }

    // MARK: dock

    func minimize() {
        model.commit()
        let area = (panel.screen ?? NSScreen.main)?.visibleFrame ?? .zero
        var f = NSRect(origin: .zero, size: Geometry.dockSize)
        if let s = UserDefaults.standard.string(forKey: dockKey), NSScreen.screens.contains(where: { $0.visibleFrame.intersects(NSRectFromString(s)) }) {
            f = NSRectFromString(s)
        } else {
            f.origin = NSPoint(x: area.maxX - f.width, y: area.midY - f.height / 2)
        }
        dock.setFrame(f, display: false)
        panel.orderOut(nil)
        model.docked()
        dock.orderFrontRegardless()
    }

    func restore() {
        dock?.orderOut(nil)
        model.undocked()
        panel?.orderFrontRegardless()
    }

    // MARK: files and menu

    private func chooseFile() {
        Files.chooseSheet { [weak self] url in
            self?.model.open(url)
            self?.restore()
        }
    }

    private func makeMenu() -> NSMenu {
        let main = NSMenu()
        let app = NSMenu()
        app.addItem(withTitle: "Settings…", action: #selector(settingsFromMenu), keyEquivalent: ",").target = self
        app.addItem(.separator())
        app.addItem(withTitle: "Quit Quack", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        main.addItem(withTitle: "Quack", action: nil, keyEquivalent: "").submenu = app
        let file = NSMenu(title: "File")
        file.addItem(withTitle: "New Sheet", action: #selector(newFromMenu), keyEquivalent: "n").target = self
        file.addItem(withTitle: "Open Sheet…", action: #selector(openFromMenu), keyEquivalent: "o").target = self
        file.addItem(withTitle: "Save", action: #selector(saveFromMenu), keyEquivalent: "s").target = self
        file.addItem(.separator())
        file.addItem(withTitle: "Test in the Card", action: #selector(testFromMenu), keyEquivalent: "t").target = self
        main.addItem(withTitle: "File", action: nil, keyEquivalent: "").submenu = file
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        main.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
        let view = NSMenu(title: "View")
        let fs = view.addItem(withTitle: "Enter Full Screen", action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "f")
        fs.keyEquivalentModifierMask = [.command, .control]
        main.addItem(withTitle: "View", action: nil, keyEquivalent: "").submenu = view
        let window = NSMenu(title: "Window")
        window.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        window.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        window.addItem(.separator())
        window.addItem(withTitle: "Quack Window", action: #selector(showMainFromMenu), keyEquivalent: "0").target = self
        window.addItem(withTitle: "Test Card", action: #selector(showCardFromMenu), keyEquivalent: "1").target = self
        main.addItem(withTitle: "Window", action: nil, keyEquivalent: "").submenu = window
        NSApp.windowsMenu = window
        return main
    }

    // From the menu bar (the main window is key; the card handles its own keys).
    @objc private func newFromMenu() { showMain(); mainState.newSheet() }
    @objc private func openFromMenu() { showMain(); mainState.chooseAndOpen() }
    @objc private func saveFromMenu() { mainState.save() }
    @objc private func testFromMenu() { mainState.testInOverlay() }
    @objc private func showMainFromMenu() { showMain() }
    @objc private func settingsFromMenu() { showCardSettings() }
    @objc private func showCardFromMenu() { restore() }
}
