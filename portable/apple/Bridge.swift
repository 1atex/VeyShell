import Combine
import SwiftUI
import UIKit
import Flutter

struct VeyHost: Identifiable, Hashable {
    var id: String
    let version: Int
    var name: String
    var group: String
    var host: String
    var port: Int
    var user: String
    var profile: [String: Any] {
        ["id": id, "version": version, "name": name, "host": host, "user": user, "port": port, "group": group]
    }
}

@MainActor
final class VeyModel: ObservableObject {
    @Published var hosts: [VeyHost] = []
    @Published var sessions: [String] = []
    @Published var offline: Set<String> = []
    @Published var busy = false
    @Published var error: String?
    @Published var ru = false
    @Published var dark = true
    @Published var palette = "mint"
    @Published var appearance = "dark"
    @Published var compact = false
    @Published var terminalFont = 14
    @Published var terminalPalette = "match"
    @Published var accountEmail = ""
    @Published var googlePending = false
    @Published var googleBusy = false
    @Published var googleBackup = false
    @Published var googleAvailable = true
    @Published var googleError = ""
    @Published var canJoin = false
    @Published var linked = false
    @Published var managed = false
    @Published var owner = false
    @Published var deviceTag: String?
    @Published var selfHost: String?
    @Published var revision = 0
    @Published var dirty = false
    @Published var syncPage = false
    @Published var autoSync = false
    @Published var syncSecrets = false
    @Published var remoteSecrets = false
    @Published var syncConflict = false
    @Published var syncError: String?
    @Published var autoBusy = false
    @Published var justLinked = false
    private let channel: FlutterMethodChannel
    private var screen: UIHostingController<VeyHome>?
    private var showHome = false

    init(messenger: FlutterBinaryMessenger) {
        channel = FlutterMethodChannel(name: "tech.veyshell.client/home", binaryMessenger: messenger)
        channel.setMethodCallHandler { [weak self] call, reply in
            guard let self, call.method == "state", let data = call.arguments as? [String: Any] else {
                reply(FlutterMethodNotImplemented)
                return
            }
            self.update(data)
            reply(nil)
        }
    }

    func tr(_ en: String, _ russian: String) -> String { ru ? russian : en }

    func call(_ method: String, _ args: [String: Any] = [:], done: ((Any?) -> Void)? = nil) {
        guard !busy else { return }
        busy = true
        error = nil
        channel.invokeMethod(method, arguments: args) { [weak self] result in
            guard let self else { return }
            self.busy = false
            if let failure = result as? FlutterError {
                self.error = failure.message ?? self.tr("Operation failed.", "Ошибка операции.")
                return
            }
            done?(result)
        }
    }

    private func update(_ data: [String: Any]) {
        showHome = data["visible"] as? Bool == true
        ru = data["ru"] as? Bool == true
        dark = data["dark"] as? Bool == true
        palette = data["palette"] as? String ?? "mint"
        appearance = data["appearance"] as? String ?? "dark"
        compact = data["compact"] as? Bool ?? false
        terminalFont = data["terminalFont"] as? Int ?? 14
        terminalPalette = data["terminalPalette"] as? String ?? "match"
        accountEmail = data["accountEmail"] as? String ?? ""
        googlePending = data["googlePending"] as? Bool ?? false
        googleBusy = data["googleBusy"] as? Bool ?? false
        googleBackup = data["googleBackup"] as? Bool ?? false
        googleAvailable = data["googleAvailable"] as? Bool ?? true
        googleError = data["googleError"] as? String ?? ""
        autoSync = data["autoSync"] as? Bool == true
        syncSecrets = data["syncSecrets"] as? Bool == true
        remoteSecrets = data["remoteSecrets"] as? Bool == true
        syncConflict = data["syncConflict"] as? Bool == true
        syncError = data["syncError"] as? String
        autoBusy = data["autoBusy"] as? Bool == true
        managed = data["managed"] as? Bool == true
        owner = data["owner"] as? Bool == true
        deviceTag = data["deviceTag"] as? String
        selfHost = data["selfHost"] as? String
        linked = data["linked"] as? Bool == true
        revision = data["revision"] as? Int ?? 0
        dirty = data["dirty"] as? Bool == true
        canJoin = data["canJoin"] as? Bool == true
        sessions = data["sessions"] as? [String] ?? []
        offline = Set(data["offline"] as? [String] ?? [])
        hosts = (data["hosts"] as? [[String: Any]] ?? []).compactMap { value -> VeyHost? in
            guard let id = value["id"] as? String, let version = value["version"] as? Int,
                  let name = value["name"] as? String,
                  let group = value["group"] as? String, let port = value["port"] as? Int,
                  let address = value["host"] as? String, let user = value["user"] as? String else { return nil }
            return VeyHost(id: id, version: version, name: name, group: group, host: address, port: port, user: user)
        }
        if let message = data["error"] as? String { error = message }
        if let sync = data["sync"] as? Bool { syncPage = sync }
        if showHome {
            attach()
        } else if let screen {
            screen.view.endEditing(true)
            screen.view.isHidden = true
        }
    }

    private func attach(attempt: Int = 0) {
        guard showHome else { return }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        guard let root = scenes.flatMap({ $0.windows }).first(where: { $0.isKeyWindow })?.rootViewController else {
            if attempt < 50 {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
                    self?.attach(attempt: attempt + 1)
                }
            }
            return
        }
        let view = screen ?? UIHostingController(rootView: VeyHome(model: self))
        if view.parent !== root {
            if view.parent != nil {
                view.willMove(toParent: nil)
                view.view.removeFromSuperview()
                view.removeFromParent()
            }
            root.addChild(view)
            view.view.frame = root.view.bounds
            view.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            root.view.addSubview(view.view)
            view.didMove(toParent: root)
            screen = view
            #if targetEnvironment(simulator)
            // CI launches the installed simulator app a second time to inspect
            // the Russian sync tab after SwiftUI has attached both tabs.
            if ProcessInfo.processInfo.environment["VEYSHELL_PREVIEW_SCREEN"] == "sync-ru" {
                DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
                    self?.ru = true
                    self?.syncPage = true
                }
            }
            #endif
        }
        view.overrideUserInterfaceStyle = dark ? .dark : .light
        view.view.backgroundColor = UIColor(VeyHomePalette(dark: dark, id: palette).base)
        view.view.isHidden = false
        root.view.bringSubviewToFront(view.view)
    }
}
