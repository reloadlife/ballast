import AppKit
import SwiftUI

struct PermissionsSettingsView: View {
    let model: AppModel
    private let signature = Access.codeSignature

    var body: some View {
        let privacy = model.overview?.lockedByPrivacy ?? 0
        let admin = model.overview?.lockedByPermissions ?? 0
        Form {
            Section {
                LabeledContent {
                    status(model.hasFullDiskAccess, on: "Allowed", off: "Not allowed")
                } label: {
                    Text("Full Disk Access")
                    Text("macOS hides Photos, Mail, iOS backups and some app data from every app until you allow this. Without it, those folders show as locked.")
                }
                if model.lostFullDiskAccess {
                    LabeledContent {
                        Button("Dismiss") { model.dismissLostFullDiskAccess() }
                            .buttonStyle(.borderless)
                    } label: {
                        Label("Full Disk Access was previously granted and dropped by macOS", systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(Theme.hazard)
                        Text(signature.preservesPermissionsAcrossUpdates
                             ? "Re-enable Ballast in Full Disk Access once; future updates signed with \(signature.label) will keep it."
                             : "This build is signed ad-hoc, so macOS resets privacy permissions on every update. Sign builds with a Developer ID certificate to keep grants across updates.")
                    }
                }
                if !model.hasFullDiskAccess {
                    HStack {
                        Spacer()
                        Button("Open Privacy Settings…") { Access.openFullDiskAccessSettings() }
                    }
                } else if privacy > 0 {
                    LabeledContent {
                        Button("Rescan Them") { Task { await model.rescanLocked() } }
                            .disabled(model.isBusyWithUserWork)
                    } label: {
                        Text("\(privacy) folder\(privacy == 1 ? " was" : "s were") skipped before access was granted")
                    }
                }
                LabeledContent {
                    status(signature.preservesPermissionsAcrossUpdates, on: signature.label, off: signature.label)
                } label: {
                    Text("App signature")
                    Text(signature.preservesPermissionsAcrossUpdates
                         ? "Signed with a stable Team ID so macOS preserves permissions across updates."
                         : "Ad-hoc builds change identity on every update, causing macOS to clear permissions.")
                }
            } footer: {
                if !model.hasFullDiskAccess {
                    Text("After allowing it in System Settings, quit and reopen Ballast.")
                }
            }

            Section {
                LabeledContent {
                    status(admin == 0, on: "None", off: "\(admin) folder\(admin == 1 ? "" : "s")")
                        .monospacedDigit()
                } label: {
                    Text("Folders that need an administrator")
                    Text("A few system folders, such as /private/var, can only be read by an administrator. An admin scan asks for your password once, measures only those folders and changes nothing.")
                }
                HStack {
                    Spacer()
                    Button("Scan as Admin…") { Task { await model.rescanLockedAsAdmin() } }
                        .disabled(admin == 0 || model.isBusyWithUserWork)
                        .help(admin == 0 ? "No folder needs an administrator right now." : "Measures only the folders that need an administrator.")
                }
            } header: {
                Text("Administrator scan")
            }
        }
        .settingsPane()
        .onAppear { model.refreshAccess() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            model.refreshAccess()
        }
    }

    /// Passed, or needs attention: each "off" state here has a button
    /// that fixes it, so it's the actionable magenta.
    private func status(_ good: Bool, on: String, off: String) -> some View {
        StatusMark(state: good ? .passed : .attention, title: good ? on : off)
    }
}
