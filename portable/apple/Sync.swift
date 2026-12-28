import SwiftUI
import Foundation
import UIKit
import CoreImage

@MainActor
struct VeySync: View {
    @ObservedObject var model: VeyModel

    private enum Operation: String, Identifiable {
        case create, push, pull, reveal, unlink, deleteVault, scan, enableSecrets, disableSecrets, enableAuto, overwrite
        var id: String { rawValue }
    }

    private enum KeySheet: String, Identifiable {
        case enter, show, scan, restored, setup, verify, migrate, device
        var id: String { rawValue }
    }

    @State private var pending: Operation?
    @State private var sheet: KeySheet?
    @State private var key = ""
    @State private var creatingPrivate = false
    @State private var destination = ""
    @State private var approved = false
    @State private var scanOptions = false
    @State private var scanSecrets = false
    @State private var copied = false
    @State private var withSecrets = false
    @State private var replace = false
    @State private var joinRequested = false
    @State private var confirmReplace = false
    @State private var status: String?
    @State private var password = ""
    @State private var repeated = ""
    @State private var removing = false
    @State private var submitting = false

    init(model: VeyModel) {
        self.model = model
    }

    private func tr(_ en: String, _ ru: String) -> String { model.tr(en, ru) }

    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark, id: model.palette) }
    private var accent: Color { palette.accent }
    private var muted: Color { .secondary }
    private var ink: Color { .primary }
    private var surface: Color { palette.base }
    private var panel: Color { palette.surface }
    private var warning: Color { model.dark ? Color(red: 1, green: 0.70, blue: 0.67) : Color(red: 0.62, green: 0.14, blue: 0.15) }
    private var accepting: Bool { model.linked ? model.syncSecrets : withSecrets }
    private var blocked: Bool { model.remoteSecrets && !model.syncSecrets }
    private var access: String {
        tr("Anyone with vault access can read your saved passwords, private keys and passphrases. Host fingerprints are verified separately on each device.",
           "Любой, у кого есть доступ к хранилищу, получит доступ к сохранённым паролям, приватным ключам и паролям к ним. Отпечатки серверов проверяются отдельно на каждом устройстве.")
    }
    private var qrWarning: String {
        tr("Anyone with a screenshot of this code can access your vault. The image disappears after 60 seconds. The key stays valid.",
           "Любой, у кого есть снимок кода, получит доступ к хранилищу. Через 60 секунд исчезнет только изображение. Сам ключ останется действительным.")
    }
    private var cancel: String { tr("Cancel", "Отмена") }
    private var recovery: String { tr("Recovery key", "Ключ восстановления") }
    private var localLoss: String {
        tr("Unsent edits will be lost. Removed or changed connections may lose their saved credentials and trusted keys.",
           "Неотправленные изменения будут потеряны. Для удалённых или изменённых подключений могут сброситься данные входа и доверенные ключи.")
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                if model.busy || model.autoBusy {
                    ProgressView().frame(maxWidth: .infinity)
                } else if let status = status, model.error == nil {
                    Label(status, systemImage: "checkmark.circle.fill")
                        .font(.subheadline).padding(14).frame(maxWidth: .infinity, alignment: .leading)
                        .background(accent.opacity(0.13), in: RoundedRectangle(cornerRadius: 18))
                }
                if model.selfHost == nil && model.deviceTag == nil { account }
                if model.linked {
                    linked
                } else {
                    unlinked
                }
            }
            .frame(maxWidth: 580).padding(16).frame(maxWidth: .infinity)
            .disabled(model.busy || model.autoBusy)
            .alert(item: $pending) { operation in confirmation(operation) }
        }
        .foregroundColor(ink)
        .tint(accent)
        .sheet(item: $sheet, onDismiss: finishSheet) { mode in
            if mode == .scan {
                VeyScanner(model: model, join: { code in
                    guard sheet == .scan, model.canJoin, model.hosts.isEmpty || replace else { sheet = nil; return }
                    key = code
                    withSecrets = scanSecrets
                    requestJoin()
                }, close: { sheet = nil })
            } else {
                keyPanel(mode)
            }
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
            password = ""; repeated = ""
            // Close a revealed key before the app switcher takes its snapshot.
            if sheet != .scan {
                key = ""
                approved = false
                joinRequested = false
                sheet = nil
            }
        }
        .onChange(of: model.linked) { _ in withSecrets = false }
    }

    private var accountError: String {
        switch model.googleError {
        case "expired": return tr("Session expired. Sign in again.", "Сеанс истёк. Войдите снова.")
        case "unavailable": return tr("Google sign-in is unavailable. Use a QR code or recovery key.", "Вход через Google пока недоступен. Используйте QR-код или ключ.")
        case "conflict": return tr("Backup changed. Sign in again.", "Копия изменилась. Войдите снова.")
        case "wrongPassword": return tr("Check your master password.", "Проверьте мастер-пароль.")
        default: return tr("Check your connection and try again.", "Проверьте соединение и повторите попытку.")
        }
    }

    private var account: some View {
        VStack(alignment: .leading, spacing: 12) {
            if model.googlePending {
                HStack {
                    ProgressView()
                    Text(tr("Continue in your browser", "Завершите вход в браузере"))
                    Spacer()
                    Button(cancel) { model.call("googleCancel") }
                }
            } else if model.accountEmail.isEmpty {
                control(tr("Sign in with Google", "Войти через Google"), "person.crop.circle") {
                    status = nil
                    model.call("googleStart")
                }
                Text(tr("Optional. Back up or restore your vault key with a master password.",
                        "По желанию. Сохраните или восстановите ключ хранилища по мастер-паролю."))
                    .font(.footnote).foregroundColor(muted)
            } else {
                HStack {
                    Image(systemName: "person.crop.circle.fill").font(.title2).foregroundColor(accent)
                    Text(verbatim: model.accountEmail).font(.subheadline.bold()).privacySensitive()
                    Spacer()
                    Button(tr("Sign out", "Выйти")) { password = ""; repeated = ""; model.call("googleLogout") }
                }
                Text(tr("15-minute session · Signing out keeps this device linked.", "Сеанс на 15 минут. Выход не отключает синхронизацию."))
                    .font(.footnote).foregroundColor(muted)
                if model.googleBackup {
                    Label(tr("Encrypted key backup", "Зашифрованная копия ключа"), systemImage: "lock.fill")
                        .font(.headline)
                    if !model.linked && model.canJoin { passwordForm }
                    Button(tr("Remove key backup", "Удалить копию ключа"), role: .destructive) { removing = true }
                        .font(.subheadline)
                        .confirmationDialog(tr("Remove the backup from your account?", "Удалить копию из аккаунта?"),
                                            isPresented: $removing, titleVisibility: .visible) {
                            Button(tr("Remove backup", "Удалить копию"), role: .destructive) {
                                password = ""; repeated = ""; model.call("googleRemove")
                            }
                            Button(cancel, role: .cancel) {}
                        } message: {
                            Text(tr("Keep your recovery key. Your vault and linked devices will stay in place.",
                                    "Сохраните ключ восстановления. Хранилище и подключения устройств сохранятся."))
                        }
                } else if model.linked && model.revision > 0 {
                    passwordForm
                } else {
                    Text(tr("No backup yet. Create a vault or link this device below first.",
                            "Копии пока нет. Создайте хранилище или подключите устройство ниже.")).font(.subheadline)
                }
            }
            if !model.googleError.isEmpty {
                Text(accountError).font(.footnote).foregroundColor(warning)
            }
        }
        .onChange(of: model.accountEmail) { _ in password = ""; repeated = "" }
        .padding(18).frame(maxWidth: .infinity, alignment: .leading)
        .background(panel, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .disabled(submitting || model.googleBusy)
    }

    private var passwordForm: some View {
        let saving = !model.googleBackup
        let valid = password.unicodeScalars.count >= 12 && password.utf8.count <= 1024 &&
            (!saving || password.utf8.elementsEqual(repeated.utf8))
        return VStack(alignment: .leading, spacing: 12) {
            if saving {
                Text(tr("Choose at least 12 characters. Keep this password safe. Google cannot recover it.",
                        "Придумайте пароль от 12 символов. Сохраните его, восстановить через Google не получится."))
                    .font(.subheadline)
            }
            SecureField(tr("Master password", "Мастер-пароль"), text: $password)
                .textContentType(saving ? .newPassword : .password)
            if saving {
                SecureField(tr("Repeat password", "Повторите пароль"), text: $repeated).textContentType(.newPassword)
            }
            control(saving ? tr("Back up key", "Сохранить копию ключа") : tr("Unlock backup", "Открыть копию"),
                    saving ? "lock.fill" : "lock.open", primary: true) {
                submitting = true
                let value = password
                password = ""; repeated = ""
                model.call(saving ? "googleSave" : "googleRestore", ["password": value]) { result in
                    submitting = false
                    guard !saving, let code = result as? String, model.canJoin,
                          model.syncPage, UIApplication.shared.applicationState == .active else { return }
                    key = code
                    replace = !model.hosts.isEmpty
                    sheet = .restored
                }
            }.disabled(!valid).opacity(valid ? 1 : 0.45)
        }
        .onChange(of: model.busy) { if !$0 { submitting = false } }
        .textFieldStyle(.roundedBorder)
    }

    private var privacyChoice: some View {
        VStack(alignment: .leading, spacing: 6) {
            Toggle(isOn: Binding(get: { accepting }, set: { enabled in
                if enabled {
                    pending = .enableSecrets
                } else if model.linked {
                    pending = .disableSecrets
                } else {
                    withSecrets = false
                }
            })) {
                Label(tr("Passwords and keys", "Пароли и ключи"), systemImage: "key")
                    .font(.body.weight(.medium))
            }.tint(accent)
            Text(accepting ? access :
                tr("Do not import saved logins here. Linked devices can still decrypt any logins in the vault.",
                   "Не импортировать данные входа сюда. Подключённые устройства всё равно могут расшифровать их в хранилище."))
                .font(.footnote).foregroundColor(muted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var unlinked: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 14) {
                    Image(systemName: "qrcode.viewfinder")
                        .font(.system(size: 36, weight: .medium)).foregroundColor(accent)
                        .frame(width: 64, height: 64)
                        .background(accent.opacity(0.12), in: RoundedRectangle(cornerRadius: 18))
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 5) {
                        Text(tr("Link this device", "Подключить устройство")).font(.title3.bold())
                        Label(tr("End-to-end encryption", "Сквозное шифрование"), systemImage: "lock.fill")
                            .font(.footnote).foregroundColor(accent)
                    }
                }
                Text(linkHint).font(.subheadline).foregroundColor(muted)
                if model.canJoin {
                    Group {
                        control(title(.scan), "qrcode.viewfinder", primary: true) { scanOptions = true }
                            .confirmationDialog(tr("What should sync?", "Что синхронизировать?"),
                                                isPresented: $scanOptions, titleVisibility: .visible) {
                                Button(tr("Servers, passwords and keys", "Серверы, пароли и ключи")) {
                                    scanSecrets = true
                                    beginScan()
                                }
                                Button(tr("Servers only", "Только серверы")) {
                                    scanSecrets = false
                                    beginScan()
                                }
                                Button(cancel, role: .cancel) {}
                            } message: {
                                Text(tr("Scan your own computer to start automatic sync. ", "Сканируйте код со своего компьютера для автообмена. ") + access)
                            }
                    }
                    control(tr("Enter recovery key", "Ввести ключ восстановления"), "key",
                            primary: !model.hosts.isEmpty) {
                        key = ""
                        replace = !model.hosts.isEmpty
                        sheet = .enter
                    }
                }
            }
            .padding(20).frame(maxWidth: .infinity, alignment: .leading)
            .background(panel, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
            privacyChoice.padding(18).background(panel, in: RoundedRectangle(cornerRadius: 20))
            VStack(alignment: .leading, spacing: 10) {
                Text(tr("First device?", "Первое устройство?")).font(.headline)
                Text(tr("Create an encrypted vault and save the recovery key to connect your other devices.",
                        "Создайте зашифрованное хранилище и сохраните ключ для подключения других устройств."))
                    .font(.subheadline).foregroundColor(muted)
                action(.create, "icloud", primary: !model.canJoin)
                control(tr("Create on my server", "Создать на своём сервере"), "server.rack") {
                    key = ""
                    replace = false
                    sheet = .setup
                }
            }
            .padding(18).background(panel, in: RoundedRectangle(cornerRadius: 20))
        }
    }

    private var linkHint: String {
        if !model.canJoin {
            return tr("An existing vault can only be linked to an empty list. You can create a vault for this list instead.",
                      "Для подключения к существующему хранилищу нужен пустой список. Можно создать новое хранилище для этого списка.")
        }
        if !model.hosts.isEmpty {
            return tr("Use a new device code or a key for the same vault to reconnect this list.",
                      "Для повторного подключения используйте новый код устройства или ключ того же хранилища.")
        }
        return tr("Open Sync on your other device and show its QR code. For a self-hosted vault, check the address before connecting.",
                  "Откройте синхронизацию на другом устройстве и покажите QR-код. Для своего сервера подтвердите адрес перед подключением.")
    }

    private var linked: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 12) {
                Label(tr("Vault linked", "Хранилище подключено"), systemImage: model.selfHost == nil ? "lock.icloud.fill" : "server.rack")
                    .font(.headline).foregroundColor(accent)
                Text(verbatim: model.selfHost ?? "veyshell.tech")
                    .font(.system(.subheadline, design: .monospaced)).foregroundColor(muted)
                if model.revision == 0 {
                    Text(model.selfHost == nil
                        ? tr("Creation unconfirmed. Retry upload or download the list.",
                             "Создание не подтверждено. Повторите отправку или скачайте список.")
                        : tr("Download the list to check whether the vault was created. If missing, unlink and create it again with the setup code.",
                             "Скачайте список для проверки. Если хранилища нет, отключите устройство и создайте хранилище заново с кодом настройки."))
                        .foregroundColor(warning)
                } else {
                    Text(tr("Revision ", "Версия ") + String(model.revision) + " · " +
                         (model.dirty ? tr("Unsent changes", "Изменения не отправлены")
                                      : tr("No unsent changes", "Нет неотправленных изменений")))
                        .font(.subheadline).foregroundColor(muted)
                }
                if model.syncConflict {
                    Label(tr("Both copies changed. Choose which list to keep. Changes will not be merged.",
                             "Обе копии изменились. Выберите, какой список сохранить. Объединения не будет."),
                          systemImage: "exclamationmark.triangle")
                        .font(.subheadline).foregroundColor(warning)
                } else if let problem = model.syncError, !problem.isEmpty {
                    Text(verbatim: problem).font(.subheadline).foregroundColor(warning)
                    if model.autoSync {
                        control(tr("Retry", "Повторить"), "arrow.clockwise") {
                            status = nil
                            model.call("syncNow")
                        }
                    }
                }
                if blocked {
                    Text(tr("The online copy includes passwords or keys. Upload is disabled until you allow credential sync.",
                            "В облаке есть пароли или ключи. Для отправки списка разрешите их синхронизацию."))
                        .font(.footnote).foregroundColor(warning)
                }
                action(model.syncConflict ? .overwrite : .push, "icloud.and.arrow.up",
                       primary: model.dirty && !model.syncConflict && !blocked)
                    .disabled(blocked).opacity(blocked ? 0.45 : 1)
                action(.pull, "icloud.and.arrow.down", primary: !model.dirty && !model.syncConflict)
            }
            .padding(18).background(panel, in: RoundedRectangle(cornerRadius: 20))
            VStack(alignment: .leading, spacing: 12) {
                Toggle(isOn: Binding(get: { model.autoSync }, set: { enabled in
                    if enabled { pending = .enableAuto } else { model.call("setAuto", ["enabled": false]) }
                })) {
                    Label(tr("Automatic sync", "Автосинхронизация"), systemImage: "arrow.triangle.2.circlepath")
                        .font(.body.weight(.medium))
                }.tint(accent)
                Text(tr("Checks for changes while VeyShell is open. Pauses on conflicts.",
                        "Проверяет изменения, пока VeyShell открыт. При конфликте ставится на паузу."))
                    .font(.footnote).foregroundColor(muted)
                Divider()
                privacyChoice
            }
            .padding(18).background(panel, in: RoundedRectangle(cornerRadius: 20))
            VStack(spacing: 12) {
                if model.revision > 0 {
                    VeyDeviceAccess(model: model) { value, owner in
                        guard model.syncPage, UIApplication.shared.applicationState == .active else { return }
                        copied = false
                        key = value
                        sheet = owner ? .migrate : .device
                    }
                    Divider()
                }
                if model.deviceTag == nil { action(.reveal, model.owner ? "key" : "qrcode") }
                action(.unlink, "rectangle.portrait.and.arrow.right")
                if model.deviceTag == nil {
                    action(.deleteVault, "trash", danger: true)
                        .disabled(model.revision == 0).opacity(model.revision == 0 ? 0.45 : 1)
                }
            }
            .padding(18).background(panel, in: RoundedRectangle(cornerRadius: 20))
        }
    }

    private func control(_ title: String, _ icon: String, primary: Bool = false,
                         danger: Bool = false, perform: @escaping () -> Void) -> some View {
        Button(action: perform) {
            Label(title, systemImage: icon)
                .font(.subheadline.weight(.semibold))
                .multilineTextAlignment(.center)
                .foregroundColor(primary ? palette.onAccent : (danger ? warning : accent))
                .padding(.horizontal, 12).padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 46)
                .background(primary ? accent : accent.opacity(0.11), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                .contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    private func action(_ op: Operation, _ icon: String, primary: Bool = false,
                        danger: Bool = false) -> some View {
        control(title(op), icon, primary: primary, danger: danger) { pending = op }
    }

    private func title(_ op: Operation) -> String {
        switch op {
        case .scan: return tr("Scan QR code", "Сканировать QR-код")
        case .enableSecrets: return tr("Allow credential sync", "Синхронизировать пароли и ключи")
        case .disableSecrets: return tr("Stop credential sync", "Отключить передачу паролей и ключей")
        case .enableAuto: return tr("Enable automatic sync", "Включить автосинхронизацию")
        case .create: return tr("Create on veyshell.tech", "Создать на veyshell.tech")
        case .push: return tr("Upload list", "Отправить список")
        case .overwrite: return tr("Keep this device’s copy", "Оставить данные устройства")
        case .pull:
            return model.syncConflict ? tr("Keep online copy", "Оставить данные сервера") :
                tr("Download list", "Скачать список")
        case .reveal: return model.owner ? tr("Show owner key", "Показать ключ владельца") : tr("Show QR code and key", "Показать QR-код и ключ")
        case .unlink: return tr("Unlink device", "Отключить устройство")
        case .deleteVault: return tr("Delete online copy", "Удалить копию с сервера")
        }
    }

    private func confirmation(_ op: Operation) -> Alert {
        let scope = accepting ? "\n\n" + access : tr("\n\nOnly server profiles will sync.", "\n\nПередаются только профили серверов.")
        let credentials = accepting ? tr("\n\nThis can replace passwords and private keys in the destination copy.",
                                        "\n\nСохранённые пароли и приватные ключи в целевой копии могут быть заменены.") : ""
        let message: String
        switch op {
        case .scan:
            message = tr("Scan a code for your previous vault to replace the local list and enable automatic sync. ",
                         "Сканирование кода прежнего хранилища заменит локальный список и включит автообмен. ") + localLoss
        case .enableSecrets:
            message = access + tr("\n\nSaved credentials can be replaced during sync.",
                                  "\n\nПри синхронизации сохранённые данные входа могут быть заменены.")
        case .disableSecrets:
            message = tr("This stops transferring credentials on this device. Existing online credentials are not deleted.",
                         "Передача данных входа остановится на этом устройстве. Уже переданные пароли и ключи останутся на сервере.")
        case .enableAuto:
            message = tr("While the app is open, it can upload unsent changes and apply online changes automatically. If both copies change, you choose which one to keep.",
                         "Пока приложение открыто, оно может отправлять местные изменения и применять изменения с сервера. При конфликте вы выберете, какую копию оставить.") + scope
        case .create:
            message = tr("Upload the encrypted list, turn on automatic sync and show the recovery key?",
                         "Отправить зашифрованный список, включить автосинхронизацию и показать ключ восстановления?") + scope + "\n\n" + qrWarning
        case .push, .overwrite:
            message = tr("Replace the online list with the encrypted list on this device? Changes made elsewhere will be lost.",
                         "Заменить список на сервере копией с устройства? Изменения с других устройств будут потеряны.") + credentials
        case .pull:
            message = tr("Replace the list on this device with the online copy? ",
                         "Заменить список на устройстве данными с сервера? ") + localLoss + credentials
        case .reveal: message = model.owner ? tr("Keep your owner key private. Anyone with it controls the vault.", "Не передавайте ключ владельца. Он даёт полный контроль над хранилищем.") : qrWarning
        case .unlink:
            message = tr("Your local list will stay, but the sync key will be removed. Save the key before unlinking so you can reconnect.",
                         "Локальный список сохранится, ключ будет удалён с устройства. Сохраните ключ заранее для повторного подключения.")
        case .deleteVault:
            message = tr("Permanently delete the online vault for every device? Local profiles will stay on this device.",
                         "Навсегда удалить хранилище с сервера для всех устройств? Локальные профили останутся на этом устройстве.")
        }
        let label = Text(title(op))
        let button: Alert.Button
        switch op {
        case .push, .overwrite, .pull, .unlink, .deleteVault:
            button = .destructive(label) { run(op) }
        default:
            button = .default(label) { run(op) }
        }
        return Alert(title: label, message: Text(message), primaryButton: button, secondaryButton: .cancel(Text(cancel)))
    }

    private func beginScan() {
        if model.hosts.isEmpty { run(.scan) } else { pending = .scan }
    }

    private func run(_ op: Operation, setup: String? = nil, host: String? = nil) {
        status = nil
        var method = op.rawValue
        var args: [String: Any] = [:]
        switch op {
        case .scan:
            guard model.canJoin else { return }
            key = ""
            replace = !model.hosts.isEmpty
            sheet = .scan
            return
        case .enableSecrets, .disableSecrets:
            let enabled = op == .enableSecrets
            if !model.linked { withSecrets = enabled; return }
            model.call("setSecrets", ["enabled": enabled])
            return
        case .enableAuto:
            model.call("setAuto", ["enabled": true])
            return
        case .overwrite:
            guard model.syncConflict, !blocked else { return }
            method = "push"
            args["force"] = true
        case .pull: args["discardLocal"] = true
        case .create:
            args["enabled"] = withSecrets
            if let setup, let host {
                args["setup"] = setup
                args["approvedHost"] = host
            }
        default: break
        }
        model.call(method, args) { result in
            switch op {
            case .create, .reveal:
                if op == .create { status = tr("Vault created.", "Хранилище создано.") }
                guard UIApplication.shared.applicationState == .active, model.syncPage,
                      let code = result as? String else { return }
                key = code
                copied = false
                sheet = .show
            case .push, .overwrite: status = tr("List uploaded.", "Список отправлен.")
            case .pull: status = tr("List downloaded.", "Список загружен.")
            case .unlink: status = tr("Device unlinked.", "Устройство отключено.")
            case .deleteVault: status = tr("Online copy deleted.", "Копия удалена.")
            default: break
            }
        }
    }

    private func keyPanel(_ mode: KeySheet) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                Image(systemName: mode == .setup || mode == .verify ? "server.rack" : "key.fill")
                    .font(.title).foregroundColor(accent)
                Text(panelTitle(mode))
                    .font(.title2.bold())
                if mode == .show || mode == .migrate || mode == .device {
                    if mode == .device || (mode == .show && !model.managed && !key.hasPrefix("vs2.") && !key.hasPrefix("vsh2.")) {
                        VeyCodeImage(key: key)
                            .accessibilityLabel(tr("Private VeyShell QR code", "Личный QR-код VeyShell"))
                        Text(qrWarning).font(.footnote.weight(.medium)).foregroundColor(warning)
                    }
                    if mode == .device {
                        Text(tr("Use this code on one device. It grants read and write access to the entire vault, including saved logins, until revoked.",
                                "Используйте код на одном устройстве. До отзыва он разрешает читать и менять всю книгу, включая данные входа."))
                    } else {
                        Text(tr("Save this key in a password manager. Anyone with it controls your vault. Never share it.",
                                "Сохраните ключ в менеджере паролей. Он даёт полный контроль над хранилищем. Никому его не передавайте."))
                    }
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
                    if mode == .migrate {
                        Text(tr("Old codes and previous Google key backups will stop working. Keep this key even if the connection drops.",
                                "Старые коды и прежние копии ключа в Google перестанут работать. Сохраните этот ключ даже при обрыве связи."))
                        control(tr("Key saved, enable", "Ключ сохранён, включить"), "shield.fill", primary: true) {
                            guard !key.isEmpty, !model.busy else { return }
                            let saved = key
                            key = ""
                            sheet = nil
                            status = nil
                            model.call("enableDevices", ["key": saved]) { _ in
                                status = tr("Pair each device with a new code.", "Подключите каждое устройство по новому коду.")
                            }
                        }
                    }
                } else if mode == .setup {
                    setupEntry
                } else if mode == .verify {
                    verifyServer
                } else if mode == .restored {
                    Label(tr("Key unlocked", "Ключ разблокирован"), systemImage: "lock.open.fill")
                        .foregroundColor(accent)
                    Text(tr("Download the server list and enable automatic sync?", "Скачать список серверов и включить автосинхронизацию?"))
                    Toggle(isOn: $withSecrets) {
                        Label(tr("Passwords and keys", "Пароли и ключи"), systemImage: "key")
                    }.tint(accent)
                    if withSecrets { Text(access).font(.footnote).foregroundColor(warning) }
                    control(title(.pull), "icloud.and.arrow.down", primary: true) {
                        if replace { confirmReplace = true } else { requestJoin() }
                    }
                    .alert(tr("Replace your local list?", "Заменить локальный список?"), isPresented: $confirmReplace) {
                        Button(tr("Replace list", "Заменить список"), role: .destructive) { requestJoin() }
                        Button(cancel, role: .cancel) {}
                    } message: { Text(localLoss) }
                } else {
                    entry
                }
                control(mode == .show ? tr("Close", "Закрыть") : cancel, "xmark") { sheet = nil }
            }.frame(maxWidth: 540).padding(24).frame(maxWidth: .infinity)
        }
        .foregroundColor(ink).tint(accent)
        .background(surface.ignoresSafeArea())
        .task {
            guard mode == .show || mode == .device || mode == .migrate else { return }
            try? await Task.sleep(nanoseconds: 60_000_000_000)
            if !Task.isCancelled && sheet == mode { key = ""; sheet = nil }
        }
    }

    private func panelTitle(_ mode: KeySheet) -> String {
        switch mode {
        case .setup, .verify: return tr("Self-hosted sync", "Свой сервер")
        case .device: return tr("Device code", "Код устройства")
        case .migrate: return tr("Save your owner key", "Сохраните ключ владельца")
        case .show where model.owner: return tr("Owner key", "Ключ владельца")
        default: return recovery
        }
    }

    private var entry: some View {
        let valid = veyKeyShape(key.trimmingCharacters(in: .whitespacesAndNewlines))
        return VStack(alignment: .leading, spacing: 16) {
            Text(tr("Enter the key from your other device to download its server list and turn on automatic sync.",
                    "Введите ключ с другого устройства, чтобы скачать список серверов и включить автосинхронизацию."))
            if withSecrets {
                Text(access).font(.footnote).foregroundColor(warning)
            }
            SecureField(tr("Device or recovery key", "Код устройства или ключ восстановления"), text: $key)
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

    private var setupEntry: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(tr("Paste the setup code from your server to create a new vault. To link an existing vault, use its QR code or recovery key instead.",
                    "Для нового хранилища вставьте код настройки с вашего сервера. Для подключения к существующему используйте QR-код или ключ восстановления."))
            SecureField("sync.example.org#…", text: $key)
                .textInputAutocapitalization(.never).disableAutocorrection(true)
                .keyboardType(.asciiCapable).privacySensitive()
                .accessibilityLabel(Text(tr("Setup code", "Код настройки")))
                .padding(16).background(panel, in: RoundedRectangle(cornerRadius: 16))
            Text(tr("This code can create vaults. Keep it private. VeyShell does not save it.",
                    "С этим кодом можно создавать хранилища. Храните его в секрете. VeyShell код не сохраняет."))
                .font(.footnote).foregroundColor(muted)
            control(tr("Check address", "Проверить адрес"), "arrow.right", primary: true) {
                requestJoin(creating: true)
            }.disabled(key.isEmpty)
        }
    }

    private var verifyServer: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(verbatim: "https://" + destination)
                .font(.system(.body, design: .monospaced)).fixedSize(horizontal: false, vertical: true)
                .padding(16).frame(maxWidth: .infinity, alignment: .leading)
                .background(panel, in: RoundedRectangle(cornerRadius: 16))
            Text(creatingPrivate
                ? tr("Create a vault on this server and upload the encrypted list? Save the recovery key. Google recovery is unavailable.",
                     "Создать хранилище на этом сервере и отправить зашифрованный список? Сохраните ключ восстановления. Восстановление через Google недоступно.")
                : tr("Only continue if you trust this server and the person who created the vault. This downloads their list and enables automatic sync.",
                     "Продолжайте, только если доверяете серверу и владельцу хранилища. Приложение загрузит список и включит автообмен."))
            Text(withSecrets ? access : tr("Only server profiles will sync.", "Передаются только профили серверов."))
                .font(.footnote).foregroundColor(withSecrets ? warning : muted)
            control(creatingPrivate ? tr("Create vault", "Создать хранилище") : tr("Connect", "Подключить"),
                    "lock.fill", primary: true) {
                approved = true
                sheet = nil
            }
        }
    }

    private func requestJoin(creating: Bool = false) {
        creatingPrivate = creating
        joinRequested = true
        sheet = nil
    }

    private func finishSheet() {
        let value = key.trimmingCharacters(in: .whitespacesAndNewlines)
        let review = joinRequested
        let host = approved ? destination : ""
        key = ""; joinRequested = false; confirmReplace = false
        approved = false; destination = ""
        guard !value.isEmpty, model.syncPage, !model.linked,
              UIApplication.shared.applicationState == .active else { return }
        if review && (creatingPrivate || value.hasPrefix("vsh1.") || value.hasPrefix("vsh2.") || value.hasPrefix("vdh2.")) {
            model.call("inspectServer", ["creating": creatingPrivate, "value": value]) { result in
                guard let address = result as? String, !address.isEmpty, model.syncPage,
                      UIApplication.shared.applicationState == .active else { return }
                key = value
                destination = address
                sheet = .verify
            }
            return
        }
        if creatingPrivate && !host.isEmpty {
            run(.create, setup: value, host: host)
            return
        }
        guard model.canJoin, review || !host.isEmpty else { return }
        status = nil
        var args: [String: Any] = ["key": value, "replaceDetached": replace, "enabled": withSecrets]
        if !host.isEmpty { args["approvedHost"] = host }
        model.call("join", args) { _ in
            model.justLinked = true
            model.syncPage = false
        }
    }
}

private struct VeyCodeImage: View {
    let key: String
    private var code: CGImage? {
        guard !key.isEmpty, let filter = CIFilter(name: "CIQRCodeGenerator") else { return nil }
        filter.setValue(Data(("veyshell:link:" + key).utf8), forKey: "inputMessage")
        filter.setValue("M", forKey: "inputCorrectionLevel")
        guard let output = filter.outputImage else { return nil }
        let context = CIContext(options: [.cacheIntermediates: false])
        return context.createCGImage(output, from: output.extent)
    }

    var body: some View {
        if let code {
            Image(decorative: code, scale: 1)
                .interpolation(.none).resizable().aspectRatio(contentMode: .fit)
                .padding(24).background(Color.white, in: RoundedRectangle(cornerRadius: 16))
                .frame(maxWidth: 268).frame(maxWidth: .infinity)
                .accessibilityElement(children: .ignore).privacySensitive()
        }
    }
}


@MainActor
private struct VeyDeviceAccess: View {
    private struct Grant: Identifiable {
        let id: String
        let label: String
    }
    @ObservedObject var model: VeyModel
    let present: (String, Bool) -> Void
    @State private var expanded = false
    @State private var rows: [Grant]?
    @State private var label = ""
    @State private var removing: Grant?
    @State private var notice = ""

    private func tr(_ en: String, _ ru: String) -> String { model.tr(en, ru) }

    private func refresh() {
        guard model.owner else { return }
        rows = nil
        model.call("devices") { result in
            guard let entries = result as? [[String: String]] else { return }
            rows = entries.compactMap { item -> Grant? in
                guard let tag = item["tag"], let name = item["label"] else { return nil }
                return Grant(id: tag, label: name)
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let tag = model.deviceTag {
                Label(tr("Linked device", "Подключённое устройство"), systemImage: "iphone")
                Text(String(tag.prefix(8))).font(.body.monospaced())
            } else {
                DisclosureGroup(isExpanded: $expanded) {
                    VStack(alignment: .leading, spacing: 14) {
                        if model.owner { ownerPanel } else { setup }
                    }.frame(maxWidth: .infinity, alignment: .leading).padding(.top, 14)
                } label: {
                    Label(tr("Devices", "Устройства"), systemImage: "laptopcomputer.and.iphone")
                        .font(.headline)
                }
                .onChange(of: expanded) { open in
                    if open { refresh() } else { rows = nil; label = ""; notice = "" }
                }
                .onChange(of: model.owner) { _ in
                    rows = nil
                    if expanded { refresh() }
                }
            }
        }
        .onChange(of: model.syncPage) { shown in
            if !shown { expanded = false; rows = nil }
        }
        .alert(item: $removing) { device in
            Alert(title: Text(tr("Revoke access?", "Отозвать доступ?")),
                  message: Text("«" + device.label + "»\n\n" + tr(
                    "All copies of this code will stop working. Other devices stay connected. Previously saved data remains on the device. Rotate SSH credentials if it was lost.",
                    "Все копии этого кода перестанут работать. Другие устройства останутся подключёнными. Скачанные данные сохранятся. При потере устройства смените пароли и ключи SSH.")),
                  primaryButton: .destructive(Text(tr("Revoke", "Отозвать"))) {
                      notice = ""
                      model.call("revokeDevice", ["tag": device.id]) { _ in
                          notice = tr("Access revoked.", "Доступ отозван.")
                          refresh()
                      }
                  }, secondaryButton: .cancel(Text(tr("Cancel", "Отмена"))))
        }
    }

    private var setup: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(tr("Give each device a separate code so you can disconnect one without affecting the others. Update all clients and your sync server first.",
                    "Выдайте каждому устройству отдельный код, чтобы отключать их по одному. Сначала обновите приложения и свой сервер синхронизации."))
            Text(tr("This device becomes the owner. You will need to pair every other device again.",
                    "Это устройство станет владельцем. Остальные нужно будет подключить заново."))
                .font(.subheadline.weight(.medium))
            Button(tr("Set up device access", "Настроить доступ")) {
                model.call("prepareOwnerKey") { result in
                    if let key = result as? String { present(key, true) }
                }
            }.buttonStyle(.borderedProminent)
        }
    }

    private var ownerPanel: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Label(tr("Owner", "Владелец"), systemImage: "checkmark.shield")
                Spacer()
                Button { refresh() } label: {
                    Image(systemName: "arrow.clockwise").frame(width: 44, height: 44)
                }.accessibilityLabel(tr("Refresh", "Обновить"))
            }
            if !notice.isEmpty {
                Label(notice, systemImage: "checkmark.circle.fill").font(.subheadline)
            }
            if let rows {
                Text(tr("Access codes", "Коды доступа") + " · \(rows.count)/15").font(.headline)
                ForEach(rows) { grant in
                    HStack {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(verbatim: grant.label).font(.body.weight(.medium))
                            Text(String(grant.id.prefix(8))).font(.footnote.monospaced()).foregroundColor(.secondary)
                        }
                        Spacer()
                        Button {
                            model.call("deviceCode", ["tag": grant.id]) { result in
                                if let key = result as? String { present(key, false) }
                            }
                        } label: { Image(systemName: "qrcode").frame(width: 44, height: 44) }
                        .accessibilityLabel(tr("Show code", "Показать код"))
                        Button(role: .destructive) { removing = grant } label: {
                            Image(systemName: "minus.circle").frame(width: 44, height: 44).foregroundColor(.red)
                        }.accessibilityLabel(tr("Revoke access", "Отозвать доступ"))
                    }
                    Divider()
                }
                if rows.count < 15 {
                    TextField(tr("Device name", "Имя устройства"), text: $label)
                        .textFieldStyle(.roundedBorder).disableAutocorrection(true)
                    Button {
                        notice = ""
                        model.call("addDevice", ["label": label]) { result in
                            label = ""
                            if let key = result as? String { present(key, false) }
                            refresh()
                        }
                    } label: { Label(tr("Add device", "Добавить устройство"), systemImage: "plus") }
                    .buttonStyle(.borderedProminent)
                    .disabled(label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                Text(tr("Each code grants read and write access to the whole vault until revoked. Use a separate code for each device.",
                        "До отзыва код разрешает читать и менять всю книгу. Выпускайте отдельный код для каждого устройства."))
                    .font(.footnote).foregroundColor(.secondary)
            }
        }
    }
}
