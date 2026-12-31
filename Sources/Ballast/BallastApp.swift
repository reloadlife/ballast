import AppKit
import SwiftUI
import UserNotifications

struct BallastApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @State private var model = AppModel.shared
    @State private var updater = AppUpdater.shared

    var body: some Scene {
        @Bindable var model = model

        WindowGroup("Ballast", id: MainWindow.id) {
            RootView(model: model).frame(minWidth: 860, minHeight: 560)
        }
        .windowToolbarStyle(.unified)
        .commands {
            UpdateCommands(updater: updater)
            CleanupCommands(model: model)
            FolderCommands()
        }

        Settings {
            SettingsView(model: model)
        }
    }
}

/// Ballast › Check for Updates…, after About. Left out of builds that
/// can't update; Settings › General says why.
struct UpdateCommands: Commands {
    let updater: AppUpdater

    var body: some Commands {
        CommandGroup(after: .appInfo) {
            if updater.isAvailable {
                Button("Check for Updates…") { updater.checkForUpdates() }
                    .disabled(!updater.canCheckForUpdates)
            }
        }
    }
}

/// Edit › Put Back Last Cleanup and Cleanup History…. No ⌘Z: that stays
/// with text fields' own undo.
struct CleanupCommands: Commands {
    let model: AppModel

    var body: some Commands {
        CommandGroup(after: .undoRedo) {
            Divider()
            Button("Put Back Last Cleanup") {
                MainWindow.show()
                model.isHistoryShown = true
                Task { await model.putBackLast() }
            }
            .disabled(model.lastRestorable == nil || model.isBusyWithUserWork)
            Button("Cleanup History…") {
                MainWindow.show()
                model.isHistoryShown = true
            }
        }
    }
}

/// File › Export…, Edit › Find Folder… and the Go menu, acting on the frontmost window.
struct FolderCommands: Commands {
    @FocusedValue(\.exportAction) private var export
    @FocusedValue(\.findAction) private var find
    @FocusedValue(\.goAction) private var go

    var body: some Commands {
        CommandGroup(replacing: .importExport) {
            Button(export?.title ?? "Export…") { export?.perform() }
                .keyboardShortcut("e", modifiers: [.command, .shift])
                .disabled(export == nil)
        }
        CommandGroup(after: .textEditing) {
            Button("Find Folder…") { find?.perform() }
                .keyboardShortcut("f")
                .disabled(find == nil)
        }
        CommandMenu("Go") {
            ForEach(Array(Screen.allCases.enumerated()), id: \.element) { index, screen in
                Button(screen.rawValue) { go?.perform(screen) }
                    .keyboardShortcut(KeyEquivalent(Character("\((index + 1) % 10)")))
            }
            .disabled(go == nil)
        }
    }
}

/// The main window, reachable from places that aren't inside it: the menu
/// bar item and notification clicks.
@MainActor
enum MainWindow {
    static let id = "main"

    /// Captured from the first view that has one, so AppKit code can open
    /// a window after the last one was closed.
    static var openWindow: OpenWindowAction?
    /// Captured so the floating menu bar panel can open SwiftUI Settings.
    static var openSettingsAction: OpenSettingsAction?

    /// Brings the main window forward, or opens one if none is left. The
    /// Dock icon comes back first so the window doesn't land behind others.
    static func show() {
        NSApp.setActivationPolicy(.regular)
        if let window = NSApp.windows.first(where: isMain) {
            if window.isMiniaturized { window.deminiaturize(nil) }
            window.makeKeyAndOrderFront(nil)
        } else {
            openWindow?(id: id)
        }
        NSApp.activate()
    }

    static func openSettings() {
        NSApp.setActivationPolicy(.regular)
        if let openSettingsAction {
            openSettingsAction()
        } else {
            NSApp.sendAction(Selector(("showSettingsWindow:")), to: nil, from: nil)
        }
        NSApp.activate()
    }

    /// SwiftUI names WindowGroup windows after the scene id ("main-AppWindow-1").
    private static func isMain(_ window: NSWindow) -> Bool {
        (window.identifier?.rawValue.hasPrefix(id) ?? false) && (window.isVisible || window.isMiniaturized)
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    private let model = AppModel.shared

    /// Whether Ballast stays open with no windows: while the menu bar item
    /// is shown. Without it, closing the last window (main or Settings) quits.
    var keepsRunningWithoutWindows: Bool { model.preferences.showMenuBarItem }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Settings › General, or `defaults write dev.mamad.Ballast AppearanceOverride dark|light`.
        Appearance.saved.apply()
        // Needed when launched via `swift run` (no .app bundle): otherwise the
        // window opens behind the terminal with no Dock icon.
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
        if Notify.isAvailable { UNUserNotificationCenter.current().delegate = self }
        watchWindows()
        MenuBarController.shared.start()
        AppUpdater.shared.start()
        // Usage data, only while it's shared: the uploader starts either way,
        // so turning sharing on later needs no relaunch.
        let telemetry = Telemetry.shared
        telemetry.record(.appOpened(menuBarItem: model.preferences.showMenuBarItem))
        telemetry.checkWidgets()
        telemetry.startUploading()
        // The menu bar item needs data even if no window ever opens.
        Task { await model.start() }
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        model.refreshAccess()
        model.rereadSettings()
    }

    /// Lets a cleanup finish the item it's on (every moved item is in the
    /// Trash log by then, so Put Back still works) and sends what's queued,
    /// giving up after a few seconds.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        let cleaning = model.isCleaning
        let uploading = Telemetry.shared.hasPendingUpload
        guard cleaning || uploading else {
            model.flushPendingWrites()
            return .terminateNow
        }
        Task {
            if cleaning { await model.finishCleaning(timeout: .seconds(10)) }
            if uploading { await Telemetry.shared.flush(timeout: .seconds(2)) }
            model.flushPendingWrites()
            NSApp.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    /// Settings saved a moment after they change: write any still waiting.
    func applicationWillTerminate(_ notification: Notification) {
        MenuBarController.shared.stop()
        model.flushPendingWrites()
    }

    // Settings counts as a window: closing the main window while Settings is
    // open leaves Settings up, and quitting waits until it's closed too.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        !keepsRunningWithoutWindows
    }

    /// Opening Ballast again (Finder, Spotlight, a login item) while it runs
    /// windowless from the menu bar brings the main window back.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { MainWindow.show() }
        return false
    }

    // MARK: Dock icon

    /// With the menu bar item on, Ballast leaves the Dock when its last
    /// window closes and comes back when one opens.
    private func watchWindows() {
        let center = NotificationCenter.default
        center.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) { [weak self] note in
            let window = note.object as? NSWindow
            MainActor.assumeIsolated { self?.windowWillClose(window) }
        }
        center.addObserver(forName: NSWindow.didBecomeKeyNotification, object: nil, queue: .main) { note in
            let window = note.object as? NSWindow
            MainActor.assumeIsolated {
                guard let window, Self.isAppWindow(window), NSApp.activationPolicy() != .regular else { return }
                NSApp.setActivationPolicy(.regular)
            }
        }
    }

    private func windowWillClose(_ closing: NSWindow?) {
        guard let closing, Self.isAppWindow(closing) else { return }
        Self.leaveDockIfWindowless(closing: closing)
    }

    /// Leaves the Dock when no app window is left, besides one that's
    /// closing, while the menu bar item keeps Ballast running. Also called
    /// when an update prompt, which may be a panel, goes away.
    static func leaveDockIfWindowless(closing: NSWindow? = nil) {
        guard AppModel.shared.preferences.showMenuBarItem else { return }
        let others = NSApp.windows.filter { $0 !== closing && isAppWindow($0) }
        if others.isEmpty { NSApp.setActivationPolicy(.accessory) }
    }

    /// Main and Settings windows; not the menu bar item's panel.
    private static func isAppWindow(_ window: NSWindow) -> Bool {
        !(window is NSPanel) && window.styleMask.contains(.titled) && (window.isVisible || window.isMiniaturized)
    }

    // MARK: Notifications

    /// Shown even while Ballast is in front, e.g. from the in-app check.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list]
    }

    /// A click opens the main window, even when Ballast runs with none.
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
    ) async {
        await MainActor.run { MainWindow.show() }
    }
}
