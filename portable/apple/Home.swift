import SwiftUI
import Foundation
import UIKit

private func veyRGB(_ hex: Int) -> Color {
    Color(red: Double(hex >> 16) / 255, green: Double((hex >> 8) & 255) / 255,
          blue: Double(hex & 255) / 255)
}

struct VeyHomePalette {
    let dark: Bool
    let id: String
    static let names = ["mint", "ocean", "violet", "amber"]

    private var tones: (background: Int, surface: Int, accent: Int, second: Int, ink: Int) {
        switch (id, dark) {
        case ("ocean", true): return (0x091525, 0x112940, 0x79beff, 0x54dccb, 0x061f3b)
        case ("ocean", false): return (0xf0f6ff, 0xffffff, 0x135daf, 0x006f72, 0xffffff)
        case ("violet", true): return (0x171325, 0x28203d, 0xc4a2ff, 0xf39ed4, 0x241039)
        case ("violet", false): return (0xf7f3ff, 0xffffff, 0x6741ab, 0x993768, 0xffffff)
        case ("amber", true): return (0x1c1611, 0x30251d, 0xffbd63, 0xff8f85, 0x341d04)
        case ("amber", false): return (0xfff7ee, 0xffffff, 0x985000, 0xab3434, 0xffffff)
        case (_, true): return (0x0d1320, 0x192333, 0x69e3c4, 0x75acff, 0x062b26)
        case (_, false): return (0xf2f5fa, 0xffffff, 0x007360, 0x1d5fc5, 0xffffff)
        }
    }

    var base: Color { veyRGB(tones.background) }
    var surface: Color { veyRGB(tones.surface) }
    var accent: Color { veyRGB(tones.accent) }
    var second: Color { veyRGB(tones.second) }
    var onAccent: Color { veyRGB(tones.ink) }
}

@MainActor
private struct VeyAppearance: View {
    @ObservedObject var model: VeyModel
    @Environment(\.dismiss) private var dismiss
    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark, id: model.palette) }

    private func title(_ id: String) -> String {
        switch id {
        case "ocean": return model.tr("Ocean", "Океан")
        case "violet": return model.tr("Violet", "Фиалка")
        case "amber": return model.tr("Amber", "Янтарь")
        default: return model.tr("Mint", "Мята")
        }
    }

    private func swatch(_ id: String) -> some View {
        let color = VeyHomePalette(dark: model.dark, id: id)
        let chosen = model.palette == id
        return Button {
            if !chosen { model.call("theme", ["palette": id]) }
        } label: {
            HStack(spacing: 16) {
                HStack(spacing: 7) {
                    Image(systemName: "chevron.right").foregroundColor(color.accent)
                    VStack(alignment: .leading, spacing: 5) {
                        Capsule().fill(color.second).frame(width: 29, height: 4)
                        Capsule().fill(color.accent).frame(width: 19, height: 4)
                    }
                }
                .font(.system(size: 13, weight: .bold)).frame(width: 74, height: 44)
                .background(color.base, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityHidden(true)
                Text(title(id)).font(.headline).foregroundColor(.primary)
                Spacer()
                Image(systemName: chosen ? "checkmark.circle.fill" : "circle")
                    .font(.title3).foregroundColor(chosen ? color.accent : .secondary)
            }
            .padding(.vertical, 4).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    var body: some View {
        NavigationView {
            Form {
                Section {
                    Toggle(isOn: Binding(get: { model.dark }, set: { dark in
                        model.call("settings", ["ru": model.ru, "dark": dark])
                    })) {
                        Label(model.tr("Dark mode", "Тёмный режим"), systemImage: "moon.fill")
                    }
                    Picker(selection: Binding(get: { model.ru }, set: { ru in
                        model.call("settings", ["ru": ru, "dark": model.dark])
                    })) {
                        Text("English").tag(false)
                        Text("Русский").tag(true)
                    } label: {
                        Label(model.tr("Language", "Язык"), systemImage: "globe")
                    }
                    .pickerStyle(.menu)
                }.listRowBackground(palette.surface)
                Section {
                    ForEach(VeyHomePalette.names, id: \.self) { id in swatch(id) }
                } header: {
                    Text(model.tr("Color theme", "Цветовая тема"))
                } footer: {
                    Text(model.tr("Applies to this device only.", "Только на этом устройстве."))
                }
                .listRowBackground(palette.surface)
            }
            .modifier(VeyListBackground(palette: palette))
            .navigationTitle(model.tr("Appearance", "Оформление"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(model.tr("Done", "Готово")) { dismiss() }
                }
            }
        }
        .navigationViewStyle(.stack)
        .disabled(model.busy)
        .tint(palette.accent)
        .preferredColorScheme(model.dark ? .dark : .light)
        .alert(model.tr("Could not save", "Не удалось сохранить"),
               isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("OK") { model.error = nil }
        } message: { Text(model.error ?? "") }
    }
}

// A fixed coordinate system keeps the terminal, the rack and their orbit aligned
// while the parent scales the whole drawing for compact screens and iPad.
private struct VeyServerArt: View {
    let palette: VeyHomePalette
    private var mint: Color { palette.accent }
    private var blue: Color { palette.second }
    private var deep: Color { palette.base }

    private func diagonal(_ from: Color, _ to: Color) -> LinearGradient {
        LinearGradient(colors: [from, to], startPoint: .topLeading, endPoint: .bottomTrailing)
    }

    private var orbit: some View {
        ZStack {
            Ellipse()
                .stroke(diagonal(blue, mint), style: StrokeStyle(lineWidth: 1, dash: [4, 6])).opacity(0.45)
                .frame(width: 322, height: 142).rotationEffect(.degrees(-19))
            Ellipse()
                .stroke(diagonal(mint, blue), lineWidth: 1).opacity(0.26)
                .frame(width: 318, height: 132).rotationEffect(.degrees(18))
            Circle().fill(mint).frame(width: 6, height: 6).offset(x: -149, y: 58)
            Circle().fill(blue).frame(width: 6, height: 6).offset(x: 144, y: -70)
            Image(systemName: "sparkle").font(.system(size: 17)).foregroundColor(blue)
                .offset(x: -45, y: -95)
            Image(systemName: "sparkle").font(.system(size: 12)).foregroundColor(mint)
                .offset(x: 126, y: 71)
        }
    }

    private var rack: some View {
        VStack(spacing: 5) {
            ForEach(0..<3, id: \.self) { _ in
                HStack(spacing: 5) {
                    ForEach(0..<6, id: \.self) { _ in
                        Capsule().fill(deep.opacity(0.7)).frame(width: 4, height: 16)
                    }
                    Spacer()
                    Circle().fill(blue).frame(width: 5, height: 5)
                    Circle().fill(mint).frame(width: 7, height: 7)
                        .shadow(color: mint, radius: 5)
                }
                .padding(.horizontal, 12).frame(width: 118, height: 34)
                .background(diagonal(blue.opacity(0.55), palette.surface),
                            in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .stroke(diagonal(blue, .white.opacity(0.05)), lineWidth: 1))
                .shadow(color: deep.opacity(0.45), radius: 3, y: 3)
            }
        }
        .padding(7).background(deep, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous)
            .stroke(diagonal(blue.opacity(0.75), .clear), lineWidth: 1))
        .rotationEffect(.degrees(9))
        .shadow(color: deep.opacity(0.25), radius: 14, y: 12)
    }

    private var brand: some View {
        ZStack {
            Path { p in
                p.move(to: CGPoint(x: 0, y: 0))
                p.addLine(to: CGPoint(x: 15, y: 0))
                p.addLine(to: CGPoint(x: 23, y: 15))
                p.addLine(to: CGPoint(x: 16, y: 27))
                p.closeSubpath()
                p.move(to: CGPoint(x: 34, y: 30))
                p.addLine(to: CGPoint(x: 46, y: 30))
                p.addLine(to: CGPoint(x: 46, y: 38))
                p.addLine(to: CGPoint(x: 29, y: 38))
                p.closeSubpath()
            }.fill(blue)
            Path { p in
                p.move(to: CGPoint(x: 17, y: 30))
                p.addLine(to: CGPoint(x: 35, y: 0))
                p.addLine(to: CGPoint(x: 50, y: 0))
                p.addLine(to: CGPoint(x: 26, y: 38))
                p.addQuadCurve(to: CGPoint(x: 17, y: 30), control: CGPoint(x: 21, y: 42))
            }.fill(diagonal(.white, mint))
        }
        .frame(width: 50, height: 40).shadow(color: mint.opacity(0.36), radius: 10)
    }

    private var terminal: some View {
        let frame = RoundedRectangle(cornerRadius: 21, style: .continuous)
        return VStack(spacing: 0) {
            HStack(spacing: 6) {
                Circle().fill(mint).frame(width: 7, height: 7)
                Circle().fill(blue).frame(width: 7, height: 7)
                Circle().fill(.white.opacity(0.26)).frame(width: 7, height: 7)
                Spacer()
            }
            .padding(.horizontal, 16).frame(height: 30).background(Color.white.opacity(0.07))
            Rectangle().fill(.white.opacity(0.12)).frame(height: 1)
            HStack(spacing: 14) {
                brand
                VStack(alignment: .leading, spacing: 9) {
                    Capsule().fill(mint).frame(width: 59, height: 5)
                    Capsule().fill(blue.opacity(0.7)).frame(width: 76, height: 5)
                    Capsule().fill(blue.opacity(0.4)).frame(width: 42, height: 5)
                }
            }.frame(maxHeight: .infinity)
        }
        .frame(width: 188, height: 129)
        .background(diagonal(palette.surface, deep))
        .clipShape(frame)
        .overlay(frame.stroke(diagonal(mint, blue.opacity(0.32)), lineWidth: 1.5))
        .rotationEffect(.degrees(-6))
        .shadow(color: deep.opacity(0.4), radius: 18, y: 13)
    }

    private var cloud: some View {
        ZStack {
            Image(systemName: "cloud.fill")
                .font(.system(size: 59)).foregroundStyle(diagonal(.white, blue))
                .shadow(color: blue.opacity(0.4), radius: 12, y: 6)
            Image(systemName: "lock.fill").font(.system(size: 18, weight: .semibold))
                .foregroundColor(palette.onAccent).offset(y: 3)
        }
    }

    var body: some View {
        ZStack {
            orbit
            rack.offset(x: 72, y: -32)
            terminal.offset(x: -31, y: 29)
            cloud.offset(x: -101, y: -51)
        }.frame(width: 340, height: 236).accessibilityHidden(true)
    }
}

private struct VeyListBackground: ViewModifier {
    let palette: VeyHomePalette

    @ViewBuilder
    func body(content: Content) -> some View {
        if #available(iOS 16.0, *) {
            content.scrollContentBackground(.hidden).background(palette.base.ignoresSafeArea())
        } else {
            content
        }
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
    @State private var collapsed: Set<String> = []
    @State private var appearance = false
    @State private var editor: VeyEditorTarget?
    @State private var removing: VeyHost?

    init(model: VeyModel) {
        self.model = model
    }

    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark, id: model.palette) }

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

    private var servers: String { model.tr("Servers", "Серверы") }
    private var syncTitle: String { model.tr("Sync", "Синхронизация") }
    private var addTitle: String { model.tr("Add server", "Добавить сервер") }
    private var liveTitle: String { model.tr("Connected only", "Только подключённые") }

    var body: some View {
        TabView(selection: $model.syncPage) {
            NavigationView {
                serverPage
            }
            .navigationViewStyle(.stack)
            .tabItem { Label(servers, systemImage: "terminal") }
            .tag(false)
            NavigationView {
                VeySync(model: model)
                    .background(palette.base.ignoresSafeArea())
                    .navigationTitle(syncTitle)
                    .navigationBarTitleDisplayMode(.large)
            }
            .navigationViewStyle(.stack)
            .tabItem { Label(syncTitle, systemImage: "icloud") }
            .tag(true)
        }
        .tint(palette.accent)
        .preferredColorScheme(model.dark ? .dark : .light)
        .environment(\.locale, Locale(identifier: model.ru ? "ru" : "en"))
        .sheet(isPresented: $appearance) { VeyAppearance(model: model) }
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
        Binding(get: { model.error != nil && editor == nil && !appearance && !model.syncPage },
                set: { if !$0 && editor == nil && !appearance && !model.syncPage { model.error = nil } })
    }

    private var serverPage: some View {
        Group {
            if model.hosts.isEmpty {
                welcome
            } else {
                list
            }
        }
        .navigationTitle(model.hosts.isEmpty ? "VeyShell" : servers)
        .navigationBarTitleDisplayMode(.large)
        .safeAreaInset(edge: .top, spacing: 0) {
            if model.justLinked {
                HStack(spacing: 10) {
                    Image(systemName: "checkmark.icloud.fill").foregroundColor(palette.accent)
                    Text(model.tr("Vault linked. Server list updated.", "Хранилище подключено. Список обновлён."))
                        .font(.subheadline.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                    Button { model.justLinked = false } label: {
                        Image(systemName: "xmark.circle.fill").frame(width: 44, height: 44)
                    }.accessibilityLabel(model.tr("Dismiss", "Закрыть"))
                }
                .padding(.leading, 16).padding(.trailing, 4).padding(.vertical, 4)
                .background(palette.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                .padding(.horizontal)
                .task {
                    try? await Task.sleep(nanoseconds: 6_000_000_000)
                    if !Task.isCancelled { model.justLinked = false }
                }
            }
        }
        .toolbar {
            ToolbarItem(placement: .navigationBarLeading) { preferences }
            ToolbarItemGroup(placement: .navigationBarTrailing) {
                if model.busy {
                    ProgressView()
                } else if !model.hosts.isEmpty {
                    Button {
                        liveOnly.toggle()
                        collapsed.removeAll()
                    } label: {
                        Image(systemName: liveOnly ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease.circle")
                    }
                    .accessibilityLabel(liveTitle)
                    .accessibilityAddTraits(liveOnly ? .isSelected : [])
                    Button { addServer() } label: {
                        Label(addTitle, systemImage: "plus")
                    }
                }
            }
        }
        .disabled(model.busy)
        .alert(model.tr("VeyShell error", "Ошибка VeyShell"), isPresented: errorVisible) {
            Button("OK") { model.error = nil }
        } message: { Text(model.error ?? "") }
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

    private var preferences: some View {
        Button { appearance = true } label: {
            Label(model.tr("Appearance and language", "Оформление и язык"), systemImage: "gearshape")
        }
    }

    private var welcome: some View {
        GeometryReader { area in
            let scale = min(1.25, area.size.width / 350, max(0.55, area.size.height / 645))
            ScrollView {
                VStack(spacing: 0) {
                    VeyServerArt(palette: VeyHomePalette(dark: true, id: model.palette)).scaleEffect(scale)
                        .frame(width: 340 * scale, height: 236 * scale)
                        .background(
                            ZStack {
                                Circle().fill(palette.second.opacity(model.dark ? 0.18 : 0.15))
                                    .offset(x: 55, y: -16)
                                Circle().fill(palette.accent.opacity(model.dark ? 0.12 : 0.08))
                                    .offset(x: -64, y: 30)
                            }.blur(radius: 56 * scale)
                        )
                    welcomeText
                        .padding(.top, 18)
                        .padding(.horizontal, 24)
                        .frame(maxWidth: 430)
                }
                .padding(.vertical, 16)
                .frame(maxWidth: .infinity, minHeight: area.size.height)
            }
        }
        .background(palette.base.ignoresSafeArea())
    }

    private var welcomeText: some View {
        VStack(spacing: 12) {
            Text(model.tr("Your first connection", "Первое подключение"))
                .font(.system(.title, design: .rounded).weight(.bold))
                .accessibilityAddTraits(.isHeader)
            Text(model.tr("Add a server to open an SSH terminal and browse files over SFTP.",
                          "Добавьте сервер, чтобы открыть терминал SSH и работать с файлами по SFTP."))
                .font(.body).foregroundColor(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Button { addServer() } label: {
                Label(addTitle, systemImage: "plus").font(.headline)
                    .frame(maxWidth: .infinity, minHeight: 28)
                    .foregroundColor(palette.onAccent)
            }
            .buttonStyle(.borderedProminent).controlSize(.large)
            .buttonBorderShape(.roundedRectangle(radius: 16))
            .padding(.top, 16)
            Button { model.syncPage = true } label: {
                Label(model.linked ? syncTitle : model.tr("Link another device", "Связать устройства"),
                      systemImage: "icloud")
                    .font(.body.weight(.medium)).frame(minHeight: 44)
            }.tint(palette.second)
        }
        .multilineTextAlignment(.center)
    }

    private func addServer() {
        editor = VeyEditorTarget(original: nil)
    }

    private var list: some View {
        let sections = groups
        return List {
            if sections.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Text(liveOnly && search.isEmpty ? model.tr("No active sessions", "Нет активных сессий") :
                            model.tr("No matching servers", "Серверы не найдены")).font(.headline)
                    Button(model.tr("Show all servers", "Показать все серверы")) {
                        search = ""
                        liveOnly = false
                        collapsed.removeAll()
                    }
                }.padding(.vertical, 8).listRowBackground(palette.surface)
            }
            ForEach(sections) { section in
                Section {
                    if !collapsed.contains(section.id) {
                        ForEach(section.hosts) { item in
                            row(item)
                                .listRowBackground(palette.surface)
                        }
                    }
                } header: {
                    sectionHeader(section)
                }
            }
        }
        .listStyle(.insetGrouped)
        .modifier(VeyListBackground(palette: palette))
        .searchable(text: $search, placement: .navigationBarDrawer(displayMode: .always),
                    prompt: Text(model.tr("Name, host or group", "Имя, адрес или группа")))
        .onChange(of: search) { _ in collapsed.removeAll() }
    }

    private func sectionHeader(_ section: VeyServerGroup) -> some View {
        let hidden = collapsed.contains(section.id)
        return Button {
            if hidden { collapsed.remove(section.id) } else { collapsed.insert(section.id) }
        } label: {
            HStack {
                Image(systemName: "chevron.right").font(.caption.bold())
                    .rotationEffect(.degrees(hidden ? 0 : 90)).foregroundColor(palette.accent)
                Text(section.id.isEmpty ? model.tr("Ungrouped", "Без группы") : section.id)
                    .font(.subheadline.weight(.semibold))
                Spacer()
                Text(String(section.hosts.count)).font(.caption.monospacedDigit())
            }
            .frame(minHeight: 40).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .textCase(nil)
    }

    private func connect(_ host: VeyHost, files: Bool) {
        model.call("connect", ["id": host.id, "sftp": files])
    }

    private func row(_ host: VeyHost) -> some View {
        let live = model.sessions.contains(host.id)
        return HStack(spacing: 8) {
            Button { connect(host, files: false) } label: {
                HStack(spacing: 12) {
                    Image(systemName: live ? "terminal.fill" : "server.rack")
                        .foregroundColor(live ? palette.accent : palette.second)
                        .frame(width: 40, height: 40)
                        .background((live ? palette.accent : palette.second).opacity(0.12),
                                    in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                    VStack(alignment: .leading, spacing: 4) {
                        Text(host.name).font(.headline)
                        Text(veyAddress(host)).font(.system(.caption, design: .monospaced))
                            .foregroundColor(.secondary)
                    }
                    Spacer(minLength: 0)
                }
                .frame(minHeight: 50).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(live ? model.tr("Connected", "Подключён") : model.tr("Disconnected", "Отключён"))
            .accessibilityHint(model.tr("Open SSH terminal", "Открыть терминал SSH"))
            Menu {
                filesButton(host)
                editButton(host)
                deleteButton(host)
            } label: {
                Image(systemName: "ellipsis.circle").font(.title3).frame(width: 44, height: 44)
            }
            .buttonStyle(.borderless)
            .accessibilityLabel(model.tr("Actions for ", "Действия для ") + host.name)
        }
        .contextMenu {
            Button { connect(host, files: false) } label: { Label("SSH", systemImage: "terminal") }
            filesButton(host)
            editButton(host)
            deleteButton(host)
        }
        .swipeActions(edge: .leading) {
            filesButton(host).tint(.blue)
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            deleteButton(host)
            editButton(host).tint(.indigo)
        }
    }

    private func filesButton(_ host: VeyHost) -> some View {
        Button { connect(host, files: true) } label: { Label("SFTP", systemImage: "folder") }
    }

    private func editButton(_ host: VeyHost) -> some View {
        Button { editor = VeyEditorTarget(original: host) } label: {
            Label(model.tr("Edit", "Изменить"), systemImage: "pencil")
        }
    }

    private func deleteButton(_ host: VeyHost) -> some View {
        Button(role: .destructive) { removing = host } label: {
            Label(model.tr("Delete", "Удалить"), systemImage: "trash")
        }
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

    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark, id: model.palette) }

    private var groups: [String] {
        let names = model.hosts.map(\.group).filter { !$0.isEmpty }
        return Set(names).sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }

    private var title: String {
        original == nil ? model.tr("New server", "Новый сервер") : model.tr("Edit server", "Изменить сервер")
    }

    var body: some View {
        NavigationView {
            Form {
                Section {
                    field(model.tr("Name (optional)", "Имя (необязательно)"), $draft.name)
                    HStack {
                        field(model.tr("Group", "Группа"), $draft.group)
                        if !groups.isEmpty {
                            Menu {
                                ForEach(groups, id: \.self) { name in
                                    Button { draft.group = name } label: {
                                        if draft.group == name {
                                            Label(name, systemImage: "checkmark")
                                        } else {
                                            Text(name)
                                        }
                                    }
                                }
                            } label: {
                                Label(model.tr("Choose group", "Выбрать группу"), systemImage: "folder")
                                    .labelStyle(.iconOnly).frame(width: 44, height: 44)
                            }.buttonStyle(.borderless)
                        }
                    }
                } header: {
                    Text(model.tr("Profile", "Профиль"))
                }.listRowBackground(palette.surface)
                Section {
                    field(model.tr("Host or IP", "Хост или IP"), $draft.host, keyboard: .asciiCapable)
                    field(model.tr("Port", "Порт"), $draft.port, keyboard: .numberPad)
                    field(model.tr("Username", "Пользователь"), $draft.user)
                } header: {
                    Text("SSH")
                } footer: {
                    Text(model.syncSecrets
                         ? model.tr("Password and key sync is enabled. Verify the host fingerprint on each device.",
                                    "Синхронизация паролей и ключей включена. Проверьте отпечаток сервера на каждом устройстве.")
                         : model.tr("Enter credentials when connecting. Credential sync is off on this device.",
                                    "Введите данные для входа при подключении. Синхронизация паролей и ключей здесь отключена."))
                }.listRowBackground(palette.surface)
            }
            .modifier(VeyListBackground(palette: palette))
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(model.tr("Cancel", "Отмена")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    if model.busy {
                        ProgressView()
                    } else {
                        Button(model.tr("Save", "Сохранить")) { save(confirmed: false) }
                    }
                }
            }
        }
        .navigationViewStyle(.stack)
        .tint(palette.accent)
        .preferredColorScheme(model.dark ? .dark : .light)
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

    private func field(_ label: String, _ text: Binding<String>, keyboard: UIKeyboardType = .default) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.caption).foregroundColor(.secondary)
            TextField(label, text: text)
                .textInputAutocapitalization(.never).disableAutocorrection(true)
                .keyboardType(keyboard).frame(minHeight: 28)
        }.padding(.vertical, 3)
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
