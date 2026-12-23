import AppKit
import Observation
import os
import SwiftUI

/// Reactive pin state shared with the SwiftUI panel so the pin indicator
/// updates immediately on click without waiting for the next telemetry tick.
@MainActor
@Observable
final class MenuBarPanelState {
    var isPinned = false
}

/// Manages the top menu bar status item with live CPU, RAM, Network, and
/// Storage indicators, plus a hover-to-peek / click-to-pin floating monitor panel.
@MainActor
final class MenuBarController: NSObject {
    static let shared = MenuBarController()

    private let model = AppModel.shared
    private let monitor = SystemMonitor.shared
    let panelState = MenuBarPanelState()

    private var statusItem: NSStatusItem?
    private var buttonHosting: NSHostingView<MenuBarStatusStrip>?
    private var trackingView: StatusHoverTrackingView?

    private var panel: MonitorFloatingPanel?
    private var panelHosting: NSHostingView<AnyView>?
    private var panelTracking: PanelHoverTrackingView?

    private(set) var isOpen = false
    var isPinned: Bool {
        get { panelState.isPinned }
        set { panelState.isPinned = newValue }
    }

    private var hoverOpenTask: Task<Void, Never>?
    private var hoverCloseTask: Task<Void, Never>?
    private var globalClickMonitor: Any?
    private var localClickMonitor: Any?
    private var localKeyMonitor: Any?
    private var observationTask: Task<Void, Never>?

    private override init() {
        super.init()
    }

    func start() {
        syncVisibility()
        startObservingPreferences()
    }

    func stop() {
        closePanel()
        removeStatusItem()
        observationTask?.cancel()
        observationTask = nil
    }

    /// Re-syncs the status item presence and monitor polling state with preferences.
    func syncVisibility() {
        let shouldShow = model.preferences.showMenuBarItem
        monitor.setMenuBarActive(shouldShow)
        if shouldShow {
            installStatusItemIfNeeded()
            updateStatusItemWidth()
        } else {
            closePanel()
            removeStatusItem()
        }
    }

    func togglePin() {
        if isOpen {
            isPinned.toggle()
            if !isPinned { scheduleHoverClose(delay: .milliseconds(200)) }
        }
    }

    func closePanel() {
        hoverOpenTask?.cancel()
        hoverOpenTask = nil
        hoverCloseTask?.cancel()
        hoverCloseTask = nil
        guard isOpen else { return }
        isOpen = false
        isPinned = false
        panel?.orderOut(nil)
        removeEventMonitors()
        monitor.endDetailedViewing()
    }

    // MARK: - Preference observation

    private func startObservingPreferences() {
        observationTask?.cancel()
        observationTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                let gate = OSAllocatedUnfairLock<(continuation: CheckedContinuation<Void, Never>?, done: Bool)>(
                    initialState: (nil, false)
                )
                let resumeOnce: @Sendable () -> Void = {
                    let cont = gate.withLock { state -> CheckedContinuation<Void, Never>? in
                        state.done = true
                        let c = state.continuation
                        state.continuation = nil
                        return c
                    }
                    cont?.resume()
                }
                await withTaskCancellationHandler {
                    await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                        let alreadyDone = gate.withLock { state -> Bool in
                            if state.done { return true }
                            state.continuation = continuation
                            return false
                        }
                        if alreadyDone {
                            continuation.resume()
                            return
                        }
                        withObservationTracking {
                            _ = self.model.preferences.showMenuBarItem
                            _ = self.model.preferences.menuBarShowsCPU
                            _ = self.model.preferences.menuBarShowsMemory
                            _ = self.model.preferences.menuBarShowsFreeSpace
                            _ = self.model.preferences.menuBarShowsNetwork
                            _ = self.model.preferences.menuBarHoverOpens
                            _ = self.model.freeBytes
                            _ = self.monitor.snapshot.timestamp
                        } onChange: {
                            resumeOnce()
                        }
                    }
                } onCancel: {
                    resumeOnce()
                }
                guard !Task.isCancelled else { return }
                // Wait one runloop turn so SwiftUI commits its updated strip before measuring width.
                await Task.yield()
                guard !Task.isCancelled else { return }
                self.syncVisibility()
            }
        }
    }

    // MARK: - Status item setup

    private func installStatusItemIfNeeded() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        statusItem = item
        guard let button = item.button else { return }

        button.title = ""
        button.image = nil
        button.target = self
        button.action = #selector(statusButtonClicked(_:))
        button.sendAction(on: [.leftMouseUp, .rightMouseUp])

        let strip = MenuBarStatusStrip(model: model, monitor: monitor)
        let hosting = NSHostingView(rootView: strip)
        hosting.translatesAutoresizingMaskIntoConstraints = false
        button.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: button.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: button.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: button.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: button.bottomAnchor),
        ])
        buttonHosting = hosting

        let tracker = StatusHoverTrackingView(frame: button.bounds)
        tracker.autoresizingMask = [.width, .height]
        tracker.onHoverChanged = { [weak self] inside in
            Task { @MainActor in self?.handleButtonHover(inside) }
        }
        button.addSubview(tracker)
        trackingView = tracker

        updateStatusItemWidth()
    }

    private func removeStatusItem() {
        if let item = statusItem {
            NSStatusBar.system.removeStatusItem(item)
        }
        statusItem = nil
        buttonHosting = nil
        trackingView = nil
    }

    private func updateStatusItemWidth() {
        DispatchQueue.main.async { [weak self] in
            guard let self, let item = self.statusItem, let hosting = self.buttonHosting else { return }
            hosting.invalidateIntrinsicContentSize()
            hosting.layoutSubtreeIfNeeded()
            let width = max(ceil(hosting.fittingSize.width), 28)
            if abs(item.length - width) > 1 {
                item.length = width
            }
        }
    }

    // MARK: - Hover & click interactions

    @objc private func statusButtonClicked(_ sender: Any?) {
        hoverOpenTask?.cancel()
        hoverCloseTask?.cancel()
        if NSApp.currentEvent?.type == .rightMouseUp {
            closePanel()
            showQuickContextMenu()
            return
        }
        if !isOpen {
            openPanel(pinned: true)
        } else if !isPinned {
            // Clicking while peeking pins the panel open.
            isPinned = true
        } else {
            closePanel()
        }
    }

    private func showQuickContextMenu() {
        guard let item = statusItem, let button = item.button else { return }
        let menu = NSMenu()
        let openItem = NSMenuItem(title: "Open Ballast", action: #selector(menuOpenBallast), keyEquivalent: "")
        openItem.target = self
        menu.addItem(openItem)

        let monitorItem = NSMenuItem(title: "Open System Monitor", action: #selector(menuOpenMonitor), keyEquivalent: "")
        monitorItem.target = self
        menu.addItem(monitorItem)

        let refreshItem = NSMenuItem(title: "Refresh Disk Index", action: #selector(menuRefreshDisk), keyEquivalent: "")
        refreshItem.target = self
        refreshItem.isEnabled = model.hasIndex && !model.isBusyWithUserWork
        menu.addItem(refreshItem)

        menu.addItem(.separator())

        let settingsItem = NSMenuItem(title: "Settings…", action: #selector(menuOpenSettings), keyEquivalent: "")
        settingsItem.target = self
        menu.addItem(settingsItem)

        let quitItem = NSMenuItem(title: "Quit Ballast", action: #selector(menuQuitBallast), keyEquivalent: "")
        quitItem.target = self
        menu.addItem(quitItem)

        item.menu = menu
        button.performClick(nil)
        item.menu = nil
    }

    @objc private func menuOpenBallast() { MainWindow.show() }
    @objc private func menuOpenMonitor() {
        model.requestedPane = .monitor
        MainWindow.show()
    }
    @objc private func menuRefreshDisk() { Task { await model.update() } }
    @objc private func menuOpenSettings() { MainWindow.openSettings() }
    @objc private func menuQuitBallast() { NSApp.terminate(nil) }

    private func handleButtonHover(_ inside: Bool) {
        if inside {
            hoverCloseTask?.cancel()
            hoverCloseTask = nil
            guard model.preferences.menuBarHoverOpens, !isOpen else { return }
            hoverOpenTask?.cancel()
            hoverOpenTask = Task { [weak self] in
                try? await Task.sleep(for: .milliseconds(160))
                guard !Task.isCancelled, let self, !self.isOpen else { return }
                if self.isMouseOverStatusButton() {
                    self.openPanel(pinned: false)
                }
            }
        } else {
            hoverOpenTask?.cancel()
            hoverOpenTask = nil
            if isOpen && !isPinned {
                scheduleHoverClose(delay: .milliseconds(260))
            }
        }
    }

    private func handlePanelHover(_ inside: Bool) {
        if inside {
            hoverCloseTask?.cancel()
            hoverCloseTask = nil
        } else if isOpen && !isPinned {
            scheduleHoverClose(delay: .milliseconds(220))
        }
    }

    private func scheduleHoverClose(delay: Duration) {
        hoverCloseTask?.cancel()
        hoverCloseTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled, let self, self.isOpen, !self.isPinned else { return }
            if !self.isMouseOverStatusButton() && !self.isMouseOverPanel() {
                self.closePanel()
            }
        }
    }

    private func isMouseOverStatusButton() -> Bool {
        guard let button = statusItem?.button, let window = button.window else { return false }
        let rect = window.convertToScreen(button.convert(button.bounds, to: nil))
        return rect.insetBy(dx: -4, dy: -6).contains(NSEvent.mouseLocation)
    }

    private func isMouseOverPanel() -> Bool {
        guard let panel else { return false }
        return panel.frame.insetBy(dx: -6, dy: -6).contains(NSEvent.mouseLocation)
    }

    // MARK: - Floating panel

    private func openPanel(pinned: Bool) {
        ensurePanel()
        guard let panel else { return }

        if !isOpen {
            isOpen = true
            monitor.beginDetailedViewing()
            model.refreshFreeSpace()
        }
        isPinned = pinned

        positionPanel(panel)
        if pinned {
            panel.orderFrontRegardless()
        } else {
            panel.orderFront(nil)
        }
        installEventMonitors()
    }

    private func ensurePanel() {
        guard panel == nil else { return }
        let p = MonitorFloatingPanel(
            contentRect: NSRect(x: 0, y: 0, width: 356, height: 480),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.level = .statusBar
        p.isFloatingPanel = true
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.hidesOnDeactivate = false
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]

        let rootView = MenuBarContent(
            model: model,
            monitor: monitor,
            panelState: panelState,
            onTogglePin: { [weak self] in self?.togglePin() },
            onDismiss: { [weak self] in self?.closePanel() },
            onResize: { [weak self] in
                DispatchQueue.main.async {
                    guard let self, let panel = self.panel, self.isOpen else { return }
                    self.panelHosting?.layoutSubtreeIfNeeded()
                    self.positionPanel(panel)
                }
            }
        )

        let container = PanelHoverTrackingView(frame: p.contentRect(forFrameRect: p.frame))
        container.autoresizingMask = [.width, .height]
        container.onHoverChanged = { [weak self] inside in
            Task { @MainActor in self?.handlePanelHover(inside) }
        }

        let hosting = NSHostingView(rootView: AnyView(rootView))
        hosting.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: container.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])

        p.contentView = container
        panel = p
        panelHosting = hosting
        panelTracking = container
    }

    private func positionPanel(_ panel: NSPanel) {
        guard let button = statusItem?.button, let buttonWindow = button.window else { return }
        let buttonRect = buttonWindow.convertToScreen(button.convert(button.bounds, to: nil))
        let screen = buttonWindow.screen ?? NSScreen.main
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let width: CGFloat = 348
        let fittingHeight = panelHosting?.fittingSize.height ?? 440
        let maxHeight = max(min(visible.height - 24, 680), 320)
        let height = min(max(ceil(fittingHeight), 260), maxHeight)

        var x = buttonRect.midX - width / 2
        let margin: CGFloat = 8
        x = min(max(x, visible.minX + margin), visible.maxX - width - margin)

        // Anchor directly below the menu bar with a 4 pt breath.
        let topY = min(buttonRect.minY - 4, visible.maxY - 4)
        let y = max(topY - height, visible.minY + margin)

        panel.setFrame(NSRect(x: round(x), y: round(y), width: width, height: height), display: true)
    }

    private func installEventMonitors() {
        removeEventMonitors()
        globalClickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.isOpen else { return }
                if !self.isMouseOverPanel() && !self.isMouseOverStatusButton() {
                    self.closePanel()
                }
            }
        }
        localClickMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] event in
            guard let self, self.isOpen else { return event }
            let targetWindow = event.window
            let statusWindow = self.statusItem?.button?.window
            if targetWindow !== self.panel && targetWindow !== statusWindow {
                self.closePanel()
            }
            return event
        }
        localKeyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, self.isOpen, event.keyCode == 53 else { return event }
            // Only intercept Escape when the floating panel itself is focused or hovered;
            // never hijack Escape from Explorer, dialogs, or sheets in the main window.
            if self.panel?.isKeyWindow == true || self.isMouseOverPanel() {
                self.closePanel()
                return nil
            }
            return event
        }
    }

    private func removeEventMonitors() {
        if let globalClickMonitor {
            NSEvent.removeMonitor(globalClickMonitor)
            self.globalClickMonitor = nil
        }
        if let localClickMonitor {
            NSEvent.removeMonitor(localClickMonitor)
            self.localClickMonitor = nil
        }
        if let localKeyMonitor {
            NSEvent.removeMonitor(localKeyMonitor)
            self.localKeyMonitor = nil
        }
    }
}

/// Non-activating borderless floating panel so hover-peek never steals keyboard
/// focus from the user's active application, while still allowing button clicks.
private final class MonitorFloatingPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

/// Transparent overlay on the status item button to detect hover enter/exit
/// without intercepting clicks.
private final class StatusHoverTrackingView: NSView {
    var onHoverChanged: ((Bool) -> Void)?
    private var area: NSTrackingArea?

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let area { removeTrackingArea(area) }
        let next = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(next)
        area = next
    }

    override func mouseEntered(with event: NSEvent) { onHoverChanged?(true) }
    override func mouseExited(with event: NSEvent) { onHoverChanged?(false) }
}

/// Tracking container inside the floating panel so hovering over the panel
/// keeps a peeked panel open until the pointer leaves.
private final class PanelHoverTrackingView: NSView {
    var onHoverChanged: ((Bool) -> Void)?
    private var area: NSTrackingArea?

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let area { removeTrackingArea(area) }
        let next = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(next)
        area = next
    }

    override func mouseEntered(with event: NSEvent) { onHoverChanged?(true) }
    override func mouseExited(with event: NSEvent) { onHoverChanged?(false) }
}
