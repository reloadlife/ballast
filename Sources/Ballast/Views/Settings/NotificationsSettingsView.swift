import AppKit
import SwiftUI
import UserNotifications

struct NotificationsSettingsView: View {
    @Bindable var model: AppModel
    @State private var permission: UNAuthorizationStatus?

    var body: some View {
        let threshold = model.preferences.lowSpaceThreshold
        Form {
            Section {
                Toggle(isOn: $model.preferences.lowSpaceAlert) {
                    Text("Warn when free space runs low")
                    Text("Checked every hour, even when Ballast is closed. At most once a day, unless space keeps dropping.")
                }
                Picker("Warn below", selection: $model.preferences.lowSpaceThresholdGB) {
                    ForEach(Preferences.lowSpaceChoices, id: \.self) { Text("\($0) GB").tag($0) }
                }
                .disabled(!model.preferences.lowSpaceAlert)
                LabeledContent("Free now") {
                    Text(model.freeBytes.bytes)
                        .monospacedDigit()
                        .foregroundStyle(model.preferences.lowSpaceAlert && model.freeBytes < threshold
                                         ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
                }
            } header: {
                Text("Low free space")
            }

            Section {
                Toggle(isOn: $model.preferences.highCPUAlert) {
                    Text("High CPU load")
                    Text("Notifies when CPU stays above the threshold for ~15 seconds and names the top app.")
                }
                Picker("CPU threshold", selection: $model.preferences.highCPUThreshold) {
                    ForEach(Preferences.percentAlertChoices, id: \.self) { Text("\($0)%").tag($0) }
                }
                .disabled(!model.preferences.highCPUAlert)

                Toggle(isOn: $model.preferences.highMemoryAlert) {
                    Text("High memory pressure")
                    Text("Notifies when RAM stays tight or macOS enters critical memory pressure.")
                }
                Picker("Memory threshold", selection: $model.preferences.highMemoryThreshold) {
                    ForEach(Preferences.percentAlertChoices, id: \.self) { Text("\($0)%").tag($0) }
                }
                .disabled(!model.preferences.highMemoryAlert)

                Toggle(isOn: $model.preferences.highTempAlert) {
                    Text("High CPU temperature")
                    Text("Notifies when AppleSMC sensors report sustained overheating.")
                }
                Picker("Temperature threshold", selection: $model.preferences.highTempThresholdC) {
                    ForEach(Preferences.tempAlertChoices, id: \.self) { Text("\($0) °C").tag($0) }
                }
                .disabled(!model.preferences.highTempAlert)
            } header: {
                Text("System monitor alerts")
            }

            Section {
                Toggle(isOn: $model.preferences.vulnerabilityAlert) {
                    Text("Vulnerable packages")
                    Text("Notifies when an OSV security check finds known advisories in Homebrew, npm, PyPI, Cargo, Go, or RubyGems.")
                }
            } header: {
                Text("Security advisories")
            }

            Section {
                LabeledContent {
                    permissionStatus
                } label: {
                    Text("Notifications")
                    if permission == .denied || permission == .notDetermined {
                        Text("Ballast can't warn you until notifications are allowed.")
                    }
                }
                if permission == .notDetermined {
                    HStack {
                        Spacer()
                        Button("Allow Notifications…") {
                            UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in
                                Task { @MainActor in await refreshPermission() }
                            }
                        }
                    }
                } else if permission == .denied {
                    HStack {
                        Spacer()
                        Button("Open Notification Settings…") { Self.openNotificationSettings() }
                    }
                }
            } footer: {
                Text("Auto-clean notifications are set up in the Auto-Clean tab.")
            }
        }
        .settingsPane()
        .task { await refreshPermission() }
        // Coming back from System Settings.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await refreshPermission() }
        }
    }

    @ViewBuilder
    private var permissionStatus: some View {
        switch permission {
        case nil:
            Text(Notify.isAvailable ? "Checking…" : "Needs the app bundle").foregroundStyle(.secondary)
        case .denied:
            status(false, "Off")
        case .notDetermined:
            status(false, "Not asked yet")
        default:
            status(true, "Allowed")
        }
    }

    /// "Off" and "Not asked yet" each have a button below that fixes them.
    private func status(_ good: Bool, _ title: String) -> some View {
        StatusMark(state: good ? .passed : .attention, title: title)
    }

    private func refreshPermission() async {
        guard Notify.isAvailable else { return }
        permission = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
    }

    static func openNotificationSettings() {
        var url = "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
        if let id = Bundle.main.bundleIdentifier { url += "?id=\(id)" }
        NSWorkspace.shared.open(URL(string: url)!)
    }
}
