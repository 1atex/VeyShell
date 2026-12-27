import SwiftUI
import Foundation
import UIKit

@MainActor
struct VeySync: View {
    @ObservedObject var model: VeyModel

    private enum Operation: String, Identifiable {
        case create, push, pull, reveal, unlink, deleteVault
        var id: String { rawValue }
    }

    private enum KeySheet: String, Identifiable {
        case enter, show
        var id: String { rawValue }
    }

    @State private var pending: Operation?
    @State private var sheet: KeySheet?
    @State private var key = ""
    @State private var copied = false
    @State private var replace = false
    @State private var joinRequested = false
    @State private var confirmReplace = false
    @State private var status: String?

    init(model: VeyModel) {
        self.model = model
    }

    private func tr(_ en: String, _ ru: String) -> String { model.tr(en, ru) }

    private func shade(_ dark: Int, _ light: Int) -> Color {
        let rgb = model.dark ? dark : light
        return Color(red: Double(rgb >> 16) / 255, green: Double((rgb >> 8) & 255) / 255,
                     blue: Double(rgb & 255) / 255)
    }

    private var ink: Color { shade(0xd9dfe6, 0x262e35) }
    private var muted: Color { shade(0xb2bdca, 0x4b565f) }
    private var accent: Color { shade(0x69e3c4, 0x007360) }
    private var surface: Color { shade(0x0d1320, 0xf2f5fa) }
    private var panel: Color { shade(0x192333, 0xffffff) }
    private var warning: Color { shade(0xffb4ab, 0x9b2625) }
    private var cancel: String { tr("Cancel", "Отмена") }
    private var recovery: String { tr("Recovery key", "Ключ восстановления") }
    private var localLoss: String {
        tr("Unsent edits will be lost. Removed or changed connections may lose their saved credentials and trusted keys.",
           "Неотправленные изменения будут потеряны. Для удалённых или изменённых подключений могут сброситься данные входа и доверенные ключи.")
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                header
                if model.busy {
                    ProgressView().frame(maxWidth: .infinity)
                } else if let status = status, model.error == nil {
                    Label(status, systemImage: "checkmark.circle.fill")
                        .font(.subheadline).padding(14).frame(maxWidth: .infinity, alignment: .leading)
                        .background(shade(0x143934, 0xd7f7ed), in: RoundedRectangle(cornerRadius: 18))
                }
                if model.linked {
                    linked
                } else {
                    unlinked
                }
            }
            .frame(maxWidth: 580).padding(16).frame(maxWidth: .infinity)
            .disabled(model.busy)
            .alert(item: $pending) { operation in confirmation(operation) }
        }
        .foregroundColor(ink)
        .tint(accent)
        .sheet(item: $sheet, onDismiss: finishSheet) { mode in
            keyPanel(mode)
        }
        .alert(tr("Sync failed", "Ошибка синхронизации"), isPresented: Binding(
            get: { model.syncPage && model.error != nil && sheet == nil },
            set: { if !$0 { model.error = nil } }
        )) {
            Button("OK") { model.error = nil }
        } message: {
            Text(verbatim: model.error ?? "")
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            // Close a revealed key before the app switcher takes its snapshot.
            if sheet == .show {
                key = ""
                sheet = nil
            }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 14) {
                Image(systemName: "lock.icloud.fill")
                    .font(.system(size: 28, weight: .medium))
                    .foregroundColor(accent)
                    .frame(width: 56, height: 56)
                    .background(accent.opacity(0.13), in: Circle())
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(model.linked ? tr("Vault linked", "Хранилище подключено") : tr("Server vault", "Хранилище серверов"))
                        .font(.headline).foregroundColor(ink)
                    Text(tr("End-to-end encryption", "Сквозное шифрование"))
                        .font(.subheadline).foregroundColor(accent)
                }
            }
            Divider()
            Label {
                Text(tr("Sync names, groups, addresses, ports and usernames on demand.",
                        "Переносите имена, группы, адреса, порты и логины вручную."))
            } icon: {
                Image(systemName: "arrow.triangle.2.circlepath").foregroundColor(shade(0x75acff, 0x1d5fc5))
            }
            Label {
                Text(tr("Passwords, private keys and server fingerprints stay on this device.",
                        "Пароли, приватные ключи и отпечатки серверов остаются на устройстве."))
            } icon: {
                Image(systemName: "key.fill").foregroundColor(shade(0x75acff, 0x1d5fc5))
            }
        }
        .font(.subheadline).foregroundColor(muted)
        .padding(20).frame(maxWidth: .infinity, alignment: .leading)
        .background(panel, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
    }

    private var unlinked: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Create a vault or link this device with your recovery key.",
                    "Создайте хранилище или подключите устройство по ключу восстановления."))
            action(.create, "plus", primary: true)
            control(tr("Link with key", "Подключить по ключу"), "link") {
                key = ""
                replace = !model.hosts.isEmpty
                sheet = .enter
            }
            .disabled(!model.canJoin).opacity(model.canJoin ? 1 : 0.45)
            if !model.canJoin {
                Text(tr("Linking an existing vault requires an empty server list.",
                        "Для подключения существующего хранилища нужен пустой список серверов."))
                    .font(.footnote).foregroundColor(muted)
            }
        }
        .padding(18).background(panel, in: RoundedRectangle(cornerRadius: 24))
    }

    private var linked: some View {
        VStack(alignment: .leading, spacing: 12) {
            if model.revision == 0 {
                Text(tr("Creation unconfirmed. Retry upload or download the list.",
                        "Создание не подтверждено. Повторите отправку или скачайте список."))
                    .foregroundColor(warning)
            } else {
                Text(tr("Revision ", "Версия ") + String(model.revision)).font(.title3.bold())
            }
            Text(model.dirty ? tr("Unsent changes", "Есть неотправленные изменения")
                             : tr("No unsent changes", "Нет неотправленных изменений"))
                .font(.subheadline).foregroundColor(muted)
            action(.push, "icloud.and.arrow.up", primary: model.dirty)
            action(.pull, "icloud.and.arrow.down", primary: !model.dirty)
            Divider().padding(.vertical, 4)
            action(.reveal, "key")
            action(.unlink, "rectangle.portrait.and.arrow.right")
            action(.deleteVault, "trash", danger: true)
                .disabled(model.revision == 0).opacity(model.revision == 0 ? 0.45 : 1)
        }
        .padding(18).background(panel, in: RoundedRectangle(cornerRadius: 24))
    }

    private func control(_ title: String, _ icon: String, primary: Bool = false,
                         danger: Bool = false, perform: @escaping () -> Void) -> some View {
        Button(action: perform) {
            Label(title, systemImage: icon)
                .font(.subheadline.weight(.semibold))
                .multilineTextAlignment(.center)
                .foregroundColor(primary ? shade(0x062b26, 0xffffff) : (danger ? warning : accent))
                .padding(.horizontal, 12).padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 46)
                .background(primary ? accent : shade(0x223147, 0xf2f5fa), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                .contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private func action(_ op: Operation, _ icon: String, primary: Bool = false,
                        danger: Bool = false) -> some View {
        control(title(op), icon, primary: primary, danger: danger) { pending = op }
    }

    private func title(_ op: Operation) -> String {
        switch op {
        case .create: return tr("Create vault", "Создать хранилище")
        case .push: return tr("Upload list", "Отправить список")
        case .pull: return tr("Download list", "Скачать список")
        case .reveal: return tr("Show recovery key", "Показать ключ")
        case .unlink: return tr("Unlink device", "Отключить устройство")
        case .deleteVault: return tr("Delete online copy", "Удалить копию с сервера")
        }
    }

    private func confirmation(_ op: Operation) -> Alert {
        let message: String
        switch op {
        case .create:
            message = tr("Upload your encrypted list to VeyShell and show the recovery key? Save it somewhere private.",
                         "Отправить зашифрованный список на сервер VeyShell и показать ключ восстановления? Сохраните его в надёжном месте.")
        case .push:
            message = tr("Replace the online list with the encrypted list on this device? Other linked devices can download it.",
                         "Заменить список на сервере зашифрованной копией с этого устройства? Другие подключённые устройства смогут её скачать.")
        case .pull:
            message = tr("Replace the list on this device with the online copy? ",
                         "Заменить список на устройстве данными с сервера? ") + localLoss
        case .reveal:
            message = tr("Make sure no one else can see your screen.", "Убедитесь, что никто не видит ваш экран.")
        case .unlink:
            message = tr("Your local list will stay, but the sync key will be removed. Save the key before unlinking so you can reconnect.",
                         "Локальный список сохранится, ключ будет удалён с устройства. Сохраните ключ заранее для повторного подключения.")
        case .deleteVault:
            message = tr("Permanently delete the online vault for every device? Local profiles will stay on this device.",
                         "Навсегда удалить хранилище с сервера для всех устройств? Локальные профили останутся на этом устройстве.")
        }
        let label = Text(title(op))
        let dangerous = op != .create && op != .reveal
        let button: Alert.Button
        if dangerous {
            button = .destructive(label) { run(op) }
        } else {
            button = .default(label) { run(op) }
        }
        return Alert(title: label, message: Text(message), primaryButton: button, secondaryButton: .cancel(Text(cancel)))
    }

    private func run(_ op: Operation) {
        status = nil
        let args: [String: Any] = op == .pull ? ["discardLocal": true] : [:]
        model.call(op.rawValue, args) { result in
            switch op {
            case .create, .reveal:
                if op == .create { status = tr("Vault created.", "Хранилище создано.") }
                guard UIApplication.shared.applicationState == .active, let code = result as? String else { return }
                key = code
                copied = false
                sheet = .show
            case .push: status = tr("List uploaded.", "Список отправлен.")
            case .pull: status = tr("List downloaded.", "Список загружен.")
            case .unlink: status = tr("Device unlinked.", "Устройство отключено.")
            case .deleteVault: status = tr("Online copy deleted.", "Копия удалена.")
            }
        }
    }

    private func keyPanel(_ mode: KeySheet) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                Image(systemName: "key.fill").font(.title).foregroundColor(accent)
                Text(recovery).font(.title2.bold())
                if mode == .show {
                    Text(tr("Save this key in a password manager. Anyone with the key can read, change or delete your online copy. Never share it.",
                            "Сохраните ключ в менеджере паролей. Любой, у кого есть ключ, может прочесть, изменить или удалить данные на сервере. Никому его не передавайте."))
                    Text(verbatim: key).font(.system(.body, design: .monospaced))
                        .fixedSize(horizontal: false, vertical: true).privacySensitive()
                        .padding(16).frame(maxWidth: .infinity, alignment: .leading)
                        .background(panel, in: RoundedRectangle(cornerRadius: 16))
                    control(tr("Copy for 60 seconds", "Скопировать на 60 секунд"), "doc.on.doc", primary: true) {
                        guard !key.isEmpty else { return }
                        UIPasteboard.general.setItems([["public.utf8-plain-text": key]],
                            options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(60)])
                        copied = true
                    }
                    if copied {
                        Text(tr("Copied on this device only.", "Скопировано только на этом устройстве."))
                            .font(.footnote).foregroundColor(muted)
                    }
                } else {
                    entry
                }
                control(mode == .show ? tr("Close", "Закрыть") : cancel, "xmark") { sheet = nil }
            }.frame(maxWidth: 540).padding(24).frame(maxWidth: .infinity)
        }
        .foregroundColor(ink).tint(accent)
        .background(surface.ignoresSafeArea())
    }

    private var entry: some View {
        let valid = key.trimmingCharacters(in: .whitespacesAndNewlines)
            .range(of: #"^vs1\.[a-zA-Z0-9_-]{43}$"#, options: .regularExpression) != nil
        return VStack(alignment: .leading, spacing: 16) {
            Text(tr("Enter the key from your other device to download its encrypted server list.",
                    "Введите ключ с другого устройства, чтобы скачать зашифрованный список серверов."))
            SecureField("vs1.…", text: $key)
                .textInputAutocapitalization(.never).disableAutocorrection(true)
                .keyboardType(.asciiCapable).privacySensitive().accessibilityLabel(Text(recovery))
                .padding(16).background(panel, in: RoundedRectangle(cornerRadius: 16))
            control(title(.pull), "icloud.and.arrow.down", primary: true) {
                if replace { confirmReplace = true } else { requestJoin() }
            }.disabled(!valid).opacity(valid ? 1 : 0.45)
        }
        .alert(tr("Reconnect this device?", "Подключить устройство снова?"), isPresented: $confirmReplace) {
            Button(tr("Replace list", "Заменить список"), role: .destructive) { requestJoin() }
            Button(cancel, role: .cancel) {}
        } message: {
            Text(tr("Only your previous vault can replace this list. ",
                    "Этот список можно заменить только содержимым прежнего хранилища. ") + localLoss)
        }
    }

    private func requestJoin() {
        joinRequested = true
        sheet = nil
    }

    private func finishSheet() {
        defer { key = ""; joinRequested = false; confirmReplace = false }
        guard joinRequested else { return }
        status = nil
        model.call("join", ["key": key.trimmingCharacters(in: .whitespacesAndNewlines), "replaceDetached": replace]) { _ in
            status = tr("Server list restored.", "Список серверов восстановлен.")
        }
    }
}
