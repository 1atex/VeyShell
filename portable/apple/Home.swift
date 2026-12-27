import SwiftUI
import Foundation

// Keep the native shell in the same palette as the desktop client's Slate theme.
private struct VeyHomePalette {
    let dark: Bool
    private func tone(_ night: Int, _ day: Int) -> Color {
        let c = dark ? night : day
        return Color(red: Double(c >> 16) / 255, green: Double((c >> 8) & 255) / 255,
                     blue: Double(c & 255) / 255)
    }
    var base: Color { tone(0x171b20, 0xf1f0eb) }
    var bar: Color { tone(0x1c2127, 0xe9e9e5) }
    var card: Color { tone(0x232930, 0xfaf9f5) }
    var field: Color { tone(0x2b333d, 0xe3e5e5) }
    var main: Color { tone(0xd9dfe6, 0x262e35) }
    var muted: Color { tone(0xb2bdca, 0x4b565f) }
    var accent: Color { tone(0xadc5dc, 0x355470) }
    var onAccent: Color { tone(0x192e43, 0xfaf9f5) }
    var selected: Color { tone(0x324559, 0xd2e0eb) }
    var connected: Color { tone(0xb6c9aa, 0x405636) }
    var wing: Color { tone(0x91dfc6, 0x265858) }
}

private struct VeyHomeMark: View {
    let palette: VeyHomePalette
    var body: some View {
        ZStack {
            Path { p in
                p.move(to: CGPoint(x: 0, y: 1))
                p.addLine(to: CGPoint(x: 10, y: 1))
                p.addLine(to: CGPoint(x: 16, y: 12))
                p.addLine(to: CGPoint(x: 11, y: 20))
                p.closeSubpath()
                p.move(to: CGPoint(x: 23, y: 21))
                p.addLine(to: CGPoint(x: 31, y: 21))
                p.addLine(to: CGPoint(x: 31, y: 26))
                p.addLine(to: CGPoint(x: 20, y: 26))
                p.closeSubpath()
            }.fill(palette.accent)
            Path { p in
                p.move(to: CGPoint(x: 12, y: 22))
                p.addLine(to: CGPoint(x: 24, y: 1))
                p.addLine(to: CGPoint(x: 34, y: 1))
                p.addLine(to: CGPoint(x: 17, y: 26))
                p.addQuadCurve(to: CGPoint(x: 12, y: 22), control: CGPoint(x: 15, y: 29))
            }.fill(palette.wing)
        }.frame(width: 34, height: 28).accessibilityHidden(true)
    }
}

private struct VeyEditorTarget: Identifiable {
    let id = UUID()
    let original: VeyHost?
}

private struct VeyServerGroup: Identifiable {
    let id: String
    let hosts: [VeyHost]
}

private func veyAddress(_ host: VeyHost) -> String {
    let address = host.host.contains(":") ? "[\(host.host)]" : host.host
    return "\(host.user)@\(address):\(host.port)"
}

@MainActor
struct VeyHome: View {
    @ObservedObject var model: VeyModel
    @State private var search = ""
    @State private var liveOnly = false
    @State private var selected: String?
    @State private var collapsed: Set<String> = []
    @State private var editor: VeyEditorTarget?
    @State private var removing: VeyHost?
    @FocusState private var searching: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(model: VeyModel) {
        self.model = model
    }

    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark) }

    private var groups: [VeyServerGroup] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
        let active = Set(model.sessions)
        let hosts = model.hosts.filter { item in
            if liveOnly && !active.contains(item.id) { return false }
            return query.isEmpty || item.name.localizedCaseInsensitiveContains(query)
                || item.group.localizedCaseInsensitiveContains(query)
                || veyAddress(item).localizedCaseInsensitiveContains(query)
        }
        let grouped = Dictionary(grouping: hosts, by: \.group)
        let keys = grouped.keys.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
        return keys.map { key in
            let rows = (grouped[key] ?? []).sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            return VeyServerGroup(id: key, hosts: rows)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            if model.syncPage {
                VeySync(model: model)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                servers
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .disabled(model.busy)
                    .alert(model.tr("VeyShell error", "Ошибка VeyShell"), isPresented: errorVisible) {
                        Button("OK") { model.error = nil }
                    } message: { Text(model.error ?? "") }
            }
            HStack(spacing: 10) {
                tab(false, "server.rack", model.tr("Servers", "Серверы"))
                tab(true, "arrow.triangle.2.circlepath", model.tr("Sync", "Синхронизация"))
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
            .background(palette.bar.ignoresSafeArea(edges: .bottom))
            .disabled(model.busy)
        }
        .background(palette.base.ignoresSafeArea())
        .tint(palette.accent)
        .preferredColorScheme(model.dark ? .dark : .light)
        .environment(\.locale, Locale(identifier: model.ru ? "ru" : "en"))
        .sheet(item: $editor, onDismiss: { model.error = nil }) { target in
            VeyHostEditor(model: model, host: target.original) {
                search = ""
                liveOnly = false
                collapsed.removeAll()
                editor = nil
            }
        }
    }

    private var errorVisible: Binding<Bool> {
        Binding(get: { model.error != nil && editor == nil && !model.syncPage },
                set: { if !$0 && editor == nil && !model.syncPage { model.error = nil } })
    }

    private func tab(_ destination: Bool, _ symbol: String, _ label: String) -> some View {
        Button {
            searching = false
            model.syncPage = destination
        } label: {
            VStack(spacing: 3) {
                Image(systemName: symbol)
                    .frame(width: 62, height: 30)
                    .background(model.syncPage == destination ? palette.selected : Color.clear, in: Capsule())
                Text(label).font(.caption).lineLimit(1).minimumScaleFactor(0.75)
            }.foregroundColor(model.syncPage == destination ? palette.main : palette.muted)
             .frame(maxWidth: .infinity).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(model.syncPage == destination ? .isSelected : [])
    }

    private var topBar: some View {
        HStack(spacing: 10) {
            VeyHomeMark(palette: palette)
            Text("VeyShell").font(.title3.bold()).lineLimit(1).minimumScaleFactor(0.75)
            Spacer()
            if model.busy { ProgressView() }
            Menu {
                Button(model.ru ? "English" : "Русский") {
                    model.call("settings", ["ru": !model.ru, "dark": model.dark])
                }
                Button(model.dark ? model.tr("Light theme", "Светлая тема") : model.tr("Dark theme", "Тёмная тема")) {
                    model.call("settings", ["ru": model.ru, "dark": !model.dark])
                }
            } label: {
                Image(systemName: "gearshape").frame(width: 44, height: 44)
            }.accessibilityLabel(model.tr("Appearance and language", "Оформление и язык"))
        }
        .padding(.horizontal, 16).padding(.vertical, 4)
        .background(palette.bar.ignoresSafeArea(edges: .top))
    }

    private var servers: some View {
        VStack(spacing: 0) {
            topBar
            if model.hosts.isEmpty {
                ScrollView {
                    VStack(spacing: 16) {
                        Image(systemName: "server.rack").font(.largeTitle)
                            .frame(width: 82, height: 82)
                            .background(palette.selected, in: Circle())
                            .accessibilityHidden(true)
                        Text(model.tr("Your first server", "Первый сервер")).font(.title2.bold())
                        Text(model.tr("Connect over SSH and browse files over SFTP. No account required.",
                                      "Подключитесь по SSH и работайте с файлами по SFTP. Аккаунт не нужен."))
                            .foregroundColor(palette.muted)
                        Button { addServer() } label: {
                            Label(model.tr("New server", "Новый сервер"), systemImage: "plus")
                                .padding(.horizontal, 16).frame(minHeight: 48)
                                .foregroundColor(palette.onAccent).background(palette.accent, in: Capsule())
                        }
                        Button(model.tr("Link another device", "Синхронизация с другим устройством")) { model.syncPage = true }
                            .frame(minHeight: 44)
                    }
                    .multilineTextAlignment(.center).padding(24).frame(maxWidth: 480)
                    .background(palette.card, in: RoundedRectangle(cornerRadius: 28, style: .continuous))
                    .padding(18).padding(.top, 28).frame(maxWidth: .infinity)
                }
            } else {
                list
            }
        }
        .foregroundColor(palette.main)
        .confirmationDialog(model.tr("Delete server?", "Удалить сервер?"),
            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            titleVisibility: .visible, presenting: removing) { host in
                Button(model.tr("Delete", "Удалить"), role: .destructive) {
                    model.call("remove", ["id": host.id])
                }
                Button(model.tr("Cancel", "Отмена"), role: .cancel) {}
            } message: { host in
                Text(veyAddress(host) + "\n" + model.tr("This removes the profile and saved credentials on this device.",
                    "Профиль и сохранённые данные входа будут удалены с этого устройства."))
            }
    }

    private func addServer() {
        searching = false
        editor = VeyEditorTarget(original: nil)
    }

    private var list: some View {
        let sections = groups
        return ScrollView {
            LazyVStack(alignment: .leading, spacing: 5) {
                HStack {
                    Text(model.tr("Servers", "Серверы")).font(.title.bold())
                        .lineLimit(1).minimumScaleFactor(0.7).accessibilityAddTraits(.isHeader)
                    Text(String(model.hosts.count)).font(.caption.bold())
                        .padding(.horizontal, 12).padding(.vertical, 5).background(palette.field, in: Capsule())
                    Spacer()
                    Button { addServer() } label: {
                        Image(systemName: "plus").font(.title3)
                            .frame(width: 46, height: 46).foregroundColor(palette.onAccent)
                            .background(palette.accent, in: RoundedRectangle(cornerRadius: 17, style: .continuous))
                    }.accessibilityLabel(model.tr("New server", "Новый сервер"))
                }.padding(.bottom, 10)
                searchBar
                if sections.isEmpty {
                    Text(model.tr("No matches", "Ничего не найдено"))
                        .foregroundColor(palette.muted).padding(.vertical, 20)
                }
                ForEach(sections) { section in
                    sectionHeader(section)
                    if !collapsed.contains(section.id) {
                        ForEach(section.hosts) { item in
                            row(item)
                        }
                    }
                }
            }
            .frame(maxWidth: 860).padding(16).frame(maxWidth: .infinity)
        }
    }

    private var searchBar: some View {
        HStack {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").foregroundColor(palette.muted)
                TextField(model.tr("Name, host or group", "Имя, адрес или группа"), text: $search)
                    .disableAutocorrection(true).textInputAutocapitalization(.never)
                    .focused($searching).submitLabel(.search)
                    .onChange(of: search) { _ in collapsed.removeAll() }
                if !search.isEmpty {
                    Button { search = "" } label: {
                        Image(systemName: "xmark.circle.fill").frame(width: 40, height: 44)
                    }.accessibilityLabel(model.tr("Clear search", "Сбросить поиск"))
                }
            }
            .padding(.leading, 14).padding(.trailing, 5).frame(minHeight: 48)
            .background(palette.field, in: Capsule())
            Button {
                liveOnly.toggle()
                collapsed.removeAll()
            } label: {
                Image(systemName: liveOnly ? "checkmark" : "power")
                    .frame(width: 48, height: 48)
                    .background(liveOnly ? palette.selected : palette.field, in: Circle())
            }
            .accessibilityLabel(model.tr("Connected only", "Только подключённые"))
            .accessibilityAddTraits(liveOnly ? .isSelected : [])
        }
    }

    private func sectionHeader(_ section: VeyServerGroup) -> some View {
        let hidden = collapsed.contains(section.id)
        return Button {
            if hidden { collapsed.remove(section.id) } else { collapsed.insert(section.id) }
        } label: {
            HStack {
                Image(systemName: hidden ? "folder" : "folder.fill")
                Text(section.id.isEmpty ? model.tr("Ungrouped", "Без группы") : section.id)
                    .font(.subheadline.weight(.medium))
                Spacer()
                Text(String(section.hosts.count)).font(.caption)
                Image(systemName: hidden ? "chevron.right" : "chevron.down").font(.caption)
            }.frame(minHeight: 44).contentShape(Rectangle()).foregroundColor(palette.muted)
        }.buttonStyle(.plain)
    }

    private func connect(_ host: VeyHost, files: Bool) {
        searching = false
        model.call("connect", ["id": host.id, "sftp": files])
    }

    private func row(_ host: VeyHost) -> some View {
        let expanded = host.id == selected
        let live = model.sessions.contains(host.id)
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 2) {
                Button {
                    searching = false
                    withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.18)) {
                        selected = expanded ? nil : host.id
                    }
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: live ? "terminal" : "server.rack")
                            .frame(width: 40, height: 40).foregroundColor(palette.onAccent)
                            .background(live ? palette.connected : palette.accent, in: Circle())
                        VStack(alignment: .leading, spacing: 4) {
                            Text(host.name).font(.headline).lineLimit(expanded ? nil : 1)
                            Text(veyAddress(host)).font(.system(.caption, design: .monospaced))
                                .lineLimit(expanded ? nil : 1).foregroundColor(palette.muted)
                        }
                        Spacer(minLength: 0)
                    }.frame(minHeight: 48).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityValue(live ? model.tr("Connected", "Подключён") : model.tr("Disconnected", "Отключён"))
                Button { connect(host, files: false) } label: {
                    Image(systemName: "terminal").frame(width: 44, height: 44)
                }.accessibilityLabel("SSH " + host.name)
            }
            if expanded { actions(host, live: live) }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(expanded ? palette.selected : palette.card,
                    in: RoundedRectangle(cornerRadius: expanded ? 26 : 16, style: .continuous))
    }

    private func actions(_ host: VeyHost, live: Bool) -> some View {
        HStack {
            Button { connect(host, files: false) } label: {
                Text(live ? model.tr("Resume", "Открыть") : "SSH")
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundColor(palette.onAccent).background(palette.accent, in: Capsule())
            }
            Button { connect(host, files: true) } label: {
                Text("SFTP").frame(maxWidth: .infinity, minHeight: 44)
                    .background(palette.field, in: Capsule())
            }
            Button { editor = VeyEditorTarget(original: host) } label: {
                Image(systemName: "pencil").frame(width: 44, height: 44)
            }.accessibilityLabel(model.tr("Edit", "Изменить"))
            Button(role: .destructive) { removing = host } label: {
                Image(systemName: "trash").frame(width: 44, height: 44)
            }.accessibilityLabel(model.tr("Delete", "Удалить"))
        }.font(.subheadline.weight(.medium))
    }
}

private struct VeyEditFields {
    var name: String
    var host: String
    var user: String
    var group: String
    var port: String

    init(_ item: VeyHost?) {
        name = item?.name ?? ""
        host = item?.host ?? ""
        user = item?.user ?? ""
        group = item?.group ?? ""
        port = String(item?.port ?? 22)
    }

    var trimmed: VeyEditFields {
        var copy = self
        copy.host = host.trimmingCharacters(in: .whitespacesAndNewlines)
        copy.name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        copy.group = group.trimmingCharacters(in: .whitespacesAndNewlines)
        copy.user = user.trimmingCharacters(in: .whitespacesAndNewlines)
        copy.port = port.trimmingCharacters(in: .whitespacesAndNewlines)
        return copy
    }
}

@MainActor
private struct VeyHostEditor: View {
    @ObservedObject var model: VeyModel
    let original: VeyHost?
    let onSave: () -> Void
    @State private var draft: VeyEditFields
    @State private var confirmEndpoint = false
    @Environment(\.dismiss) private var dismiss

    init(model: VeyModel, host: VeyHost?, onSave: @escaping () -> Void) {
        self.model = model
        original = host
        self.onSave = onSave
        _draft = State(initialValue: VeyEditFields(host))
    }

    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark) }

    private var groups: [String] {
        let names = model.hosts.map(\.group).filter { !$0.isEmpty }
        return Set(names).sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }

    private func field(_ label: String, _ text: Binding<String>, keyboard: UIKeyboardType = .default) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(label).font(.subheadline).foregroundColor(palette.muted)
            TextField(label, text: text)
                .textInputAutocapitalization(.never)
                .disableAutocorrection(true)
                .keyboardType(keyboard)
                .padding(.horizontal, 14).frame(minHeight: 50)
                .background(palette.field, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button { dismiss() } label: {
                    Image(systemName: "xmark").frame(width: 44, height: 44)
                }.accessibilityLabel(model.tr("Cancel", "Отмена"))
                Text(original == nil ? model.tr("New server", "Новый сервер") : model.tr("Edit server", "Изменить сервер"))
                    .font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
                if model.busy { ProgressView() }
            }.padding(.horizontal, 10).padding(.vertical, 8)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    field(model.tr("Name (optional)", "Имя (необязательно)"), $draft.name)
                    field(model.tr("Host or IP", "Хост или IP"), $draft.host, keyboard: .asciiCapable)
                    field(model.tr("Port", "Порт"), $draft.port, keyboard: .numberPad)
                    field(model.tr("Username", "Пользователь"), $draft.user)
                    field(model.tr("Group", "Группа"), $draft.group)
                    if !groups.isEmpty {
                        ScrollView(.horizontal, showsIndicators: false) {
                            LazyHStack(spacing: 8) {
                                ForEach(groups, id: \.self) { name in
                                    Button { draft.group = name } label: {
                                        Text(name).font(.subheadline)
                                            .padding(.horizontal, 14).frame(minHeight: 44)
                                            .background(draft.group == name ? palette.selected : palette.field, in: Capsule())
                                    }
                                }
                            }
                        }
                    }
                    Text(model.tr("Enter credentials when connecting. Passwords and private keys stay on this device.",
                                  "Введите данные для входа при подключении. Пароли и приватные ключи останутся на этом устройстве."))
                        .font(.footnote).foregroundColor(palette.muted)
                    Button { save(confirmed: false) } label: {
                        Label(model.tr("Save", "Сохранить"), systemImage: "checkmark")
                            .font(.headline).frame(maxWidth: .infinity, minHeight: 50)
                            .foregroundColor(palette.onAccent).background(palette.accent, in: Capsule())
                    }
                }
                .padding(20)
            }
        }
        .background(palette.base.ignoresSafeArea())
        .foregroundColor(palette.main)
        .disabled(model.busy)
        .interactiveDismissDisabled(model.busy)
        .confirmationDialog(model.tr("Change SSH destination?", "Сменить адрес SSH?"),
                            isPresented: $confirmEndpoint, titleVisibility: .visible) {
            Button(model.tr("Change", "Изменить"), role: .destructive) { save(confirmed: true) }
            Button(model.tr("Cancel", "Отмена"), role: .cancel) {}
        } message: {
            Text(model.tr("Changing the host, port or login removes the saved password, private key and trusted host fingerprint for this profile.",
                          "При смене адреса, порта или логина будут удалены сохранённый пароль, приватный ключ и доверенный отпечаток этого профиля."))
        }
        .alert(model.tr("Cannot save", "Не удалось сохранить"),
               isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("OK") { model.error = nil }
        } message: {
            Text(model.error ?? "")
        }
    }

    private func save(confirmed: Bool) {
        guard !model.busy else { return }
        let fields = draft.trimmed
        guard fields.host.range(of: "^[a-zA-Z0-9._:-]{1,253}$", options: .regularExpression) != nil else {
            model.error = model.tr("Enter a host name or IP without a protocol or port.",
                                   "Укажите имя хоста или IP без протокола и порта.")
            return
        }
        guard let port = Int(fields.port), (1...65535).contains(port) else {
            model.error = model.tr("Enter a port between 1 and 65535.", "Укажите порт от 1 до 65535.")
            return
        }
        guard !fields.user.isEmpty, fields.user.utf16.count <= 128,
              fields.user.rangeOfCharacter(from: .whitespacesAndNewlines) == nil else {
            model.error = model.tr("Enter a username without spaces.", "Укажите логин без пробелов.")
            return
        }
        guard fields.name.utf16.count <= 80, fields.group.utf16.count <= 256 else {
            model.error = model.tr("Use up to 80 characters for a name and 256 for a group.",
                                   "Максимум 80 символов в имени и 256 в группе.")
            return
        }
        if let old = original, !confirmed,
           (fields.host != old.host || port != old.port || fields.user != old.user) {
            confirmEndpoint = true
            return
        }
        let name = fields.name.isEmpty ? String(fields.host.prefix(80)) : fields.name
        model.call("save", ["id": original?.id ?? "", "name": name, "host": fields.host,
                            "group": fields.group, "port": port, "user": fields.user]) { _ in
            onSave()
        }
    }
}
