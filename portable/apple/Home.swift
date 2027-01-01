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
    static let names = ["mint", "ocean", "violet", "amber", "rose", "graphite"]

    private var tones: (background: Int, surface: Int, accent: Int, second: Int, ink: Int) {
        switch (id, dark) {
        case ("ocean", true): return (0x091525, 0x112940, 0x79beff, 0x54dccb, 0x061f3b)
        case ("ocean", false): return (0xf0f6ff, 0xffffff, 0x135daf, 0x006f72, 0xffffff)
        case ("violet", true): return (0x171325, 0x28203d, 0xc4a2ff, 0xf39ed4, 0x241039)
        case ("violet", false): return (0xf7f3ff, 0xffffff, 0x6741ab, 0x993768, 0xffffff)
        case ("amber", true): return (0x1c1611, 0x30251d, 0xffbd63, 0xff8f85, 0x341d04)
        case ("amber", false): return (0xfff7ee, 0xffffff, 0x985000, 0xab3434, 0xffffff)
        case ("rose", true): return (0x21141d, 0x36212d, 0xffaac7, 0xffca98, 0x401324)
        case ("rose", false): return (0xfff3f6, 0xffffff, 0x9e315f, 0x8e451e, 0xffffff)
        case ("graphite", true): return (0x101113, 0x212327, 0xe2e6ef, 0xa5ccff, 0x15171b)
        case ("graphite", false): return (0xf3f4f6, 0xffffff, 0x333a46, 0x184f86, 0xffffff)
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

private struct VeyChoiceStyle: ViewModifier {
    @Environment(\.dynamicTypeSize) private var typeSize

    @ViewBuilder
    func body(content: Content) -> some View {
        if typeSize.isAccessibilitySize {
            content.pickerStyle(.menu).frame(minHeight: 44)
        } else {
            content.pickerStyle(.segmented)
        }
    }
}

private struct VeyHostBadge: View {
    let palette: VeyHomePalette
    let live: Bool
    let compact: Bool

    var body: some View {
        let color = live ? palette.accent : palette.second
        let size: CGFloat = compact ? 30 : 42
        Image(systemName: live ? "terminal.fill" : "server.rack")
            .font(.system(size: compact ? 15 : 19, weight: .medium))
            .foregroundColor(color)
            .frame(width: size, height: size)
            .background(color.opacity(0.13), in: RoundedRectangle(cornerRadius: size * 0.32, style: .continuous))
            .overlay(alignment: .bottomTrailing) {
                if live {
                    Circle().fill(palette.accent).frame(width: 11, height: 11)
                        .overlay(Circle().stroke(palette.surface, lineWidth: 2))
                }
            }
            .accessibilityHidden(true)
    }
}

@MainActor
private struct VeyAppearance: View {
    @ObservedObject var model: VeyModel
    let selected: Bool
    @Environment(\.dynamicTypeSize) private var typeSize
    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark, id: model.palette) }
    private func tr(_ en: String, _ ru: String) -> String { model.tr(en, ru) }

    private func title(_ id: String) -> String {
        switch id {
        case "ocean": return tr("Ocean", "Океан")
        case "violet": return tr("Violet", "Фиалка")
        case "amber": return tr("Amber", "Янтарь")
        case "rose": return tr("Rose", "Роза")
        case "graphite": return tr("Graphite", "Графит")
        default: return tr("Mint", "Мята")
        }
    }

    private func save(_ key: String, _ value: Any) {
        model.call("theme", [key: value])
    }

    private func heading(_ text: String) -> some View {
        Text(text).font(.system(.title3, design: .rounded).bold()).accessibilityAddTraits(.isHeader)
    }

    private var account: some View {
        Button { model.syncPage = true } label: {
            HStack(spacing: 12) {
                Image(systemName: model.accountEmail.isEmpty ? "person.crop.circle" : "person.crop.circle.fill")
                    .font(.system(size: 32)).foregroundColor(palette.accent)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(tr("Account & sync", "Аккаунт и синхронизация")).font(.headline)
                    if !model.accountEmail.isEmpty {
                        Text(verbatim: model.accountEmail).font(.subheadline)
                            .foregroundColor(.secondary).privacySensitive()
                    } else if model.googleAvailable {
                        Text(tr("Sign in with Google", "Войти через Google")).font(.subheadline).foregroundColor(palette.accent)
                    } else {
                        Text((model.linked || !model.canJoin) ? tr("Manage vault", "Управление хранилищем") :
                                tr("Link a device", "Связать устройства")).font(.subheadline).foregroundColor(.secondary)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").font(.caption.bold()).foregroundColor(.secondary)
            }
            .padding(16).background(palette.surface, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    private var mode: some View {
        Picker(tr("Display mode", "Режим экрана"), selection: Binding(
            get: { model.appearance }, set: { save("appearance", $0) }
        )) {
            Text(tr("System", "Система")).tag("system")
            Text(tr("Light", "Светлый")).tag("light")
            Text(tr("Dark", "Тёмный")).tag("dark")
        }.modifier(VeyChoiceStyle())
    }

    // Miniatures use the actual theme colors, with no user or host data.
    private func swatch(_ id: String) -> some View {
        let color = VeyHomePalette(dark: model.dark, id: id)
        let chosen = model.palette == id
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        return Button {
            if !chosen { save("palette", id) }
        } label: {
            VStack(spacing: 7) {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Image(systemName: "terminal.fill").foregroundColor(color.accent)
                        Spacer()
                        if chosen {
                            Image(systemName: "checkmark.circle.fill").foregroundColor(color.accent)
                        }
                    }.font(.system(size: 17))
                    Capsule().fill(color.second).frame(width: 40, height: 4)
                    HStack(spacing: 4) {
                        Capsule().fill(color.accent).frame(width: 22, height: 4)
                        Capsule().fill(color.second.opacity(0.5)).frame(width: 26, height: 4)
                    }
                }
                .padding(13).background(color.surface, in: shape)
                .overlay(shape.strokeBorder(chosen ? color.accent : color.second.opacity(0.20),
                                            lineWidth: chosen ? 2 : 1))
                .accessibilityHidden(true)
                Text(title(id)).font(.subheadline.weight(chosen ? .bold : .regular))
                    .foregroundColor(chosen ? color.accent : .primary)
            }.contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    private var swatchColumns: [GridItem] {
        let count = typeSize.isAccessibilitySize ? 1 : (typeSize >= .xxLarge ? 2 : 3)
        return Array(repeating: GridItem(.flexible(), spacing: 10), count: count)
    }

    private var themes: some View {
        VStack(alignment: .leading, spacing: 14) {
            heading(tr("Color theme", "Цветовая тема"))
            mode
            LazyVGrid(columns: swatchColumns, spacing: 16) {
                ForEach(VeyHomePalette.names, id: \.self) { id in swatch(id) }
            }
        }
    }

    private var density: some View {
        VStack(alignment: .leading, spacing: 14) {
            heading(tr("Server list", "Список серверов"))
            VStack(spacing: 14) {
                HStack(spacing: 10) {
                    VeyHostBadge(palette: palette, live: true, compact: model.compact)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("web-01").font(model.compact ? .subheadline.bold() : .headline)
                        Text(verbatim: "dev@example.org:22").font(.system(.caption, design: .monospaced))
                            .foregroundColor(.secondary)
                    }
                    Spacer(minLength: 0)
                    if !model.compact {
                        Image(systemName: "folder").foregroundColor(palette.accent)
                    } else {
                        Image(systemName: "ellipsis").foregroundColor(palette.accent)
                    }
                }
                .padding(.vertical, model.compact ? 0 : 7).accessibilityHidden(true)
                Picker(tr("Row spacing", "Плотность списка"), selection: Binding(
                    get: { model.compact }, set: { save("compact", $0) }
                )) {
                    Text(tr("Standard", "Обычная")).tag(false)
                    Text(tr("Compact", "Компактная")).tag(true)
                }.modifier(VeyChoiceStyle())
            }
            .padding(16).background(palette.surface, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        }
    }

    private var terminalColors: (base: Color, text: Color, prompt: Color) {
        switch model.terminalPalette {
        case "carbon": return (veyRGB(0x101216), veyRGB(0xe0e5ef), veyRGB(0x6de2be))
        case "solar": return (veyRGB(0x002b36), veyRGB(0xb1c7c9), veyRGB(0x4bd6bb))
        case "paper": return (veyRGB(0xf7f4ec), veyRGB(0x272c37), veyRGB(0x08635d))
        default: return (palette.base, veyRGB(model.dark ? 0xd9dfe6 : 0x262e35), palette.accent)
        }
    }

    private var terminalPreview: some View {
        let colors = terminalColors
        return VStack(alignment: .leading, spacing: 5) {
            Text("dev@web ~ $ ").foregroundColor(colors.prompt) + Text("pwd")
            Text("/home/dev")
            HStack(spacing: 4) {
                Text("$")
                Rectangle().fill(colors.prompt)
                    .frame(width: CGFloat(model.terminalFont) * 0.6, height: CGFloat(model.terminalFont))
            }.foregroundColor(colors.prompt)
        }
        .font(.system(size: CGFloat(model.terminalFont), design: .monospaced))
        .foregroundColor(colors.text)
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(colors.base, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityHidden(true)
    }

    private var terminal: some View {
        VStack(alignment: .leading, spacing: 14) {
            heading(tr("Terminal", "Терминал"))
            VStack(alignment: .leading, spacing: 10) {
                terminalPreview
                HStack {
                    Text(tr("Colors", "Цвета"))
                    Spacer()
                    Picker(tr("Terminal colors", "Цвета терминала"), selection: Binding(
                        get: { model.terminalPalette }, set: { save("terminalPalette", $0) }
                    )) {
                        Text(tr("Match theme", "Как в приложении")).tag("match")
                        Text(tr("Carbon", "Уголь")).tag("carbon")
                        Text(tr("Solar", "Солярис")).tag("solar")
                        Text(tr("Paper", "Бумага")).tag("paper")
                    }.pickerStyle(.menu).frame(minHeight: 44)
                }
                Divider()
                Stepper(value: Binding(get: { model.terminalFont }, set: { save("terminalFont", $0) }), in: 11...22) {
                    Text(tr("Font size · ", "Размер шрифта · ") + String(model.terminalFont)).monospacedDigit()
                }.frame(minHeight: 44)
            }.padding(16).background(palette.surface, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                account
                themes
                density
                terminal
                VStack(alignment: .leading, spacing: 12) {
                    heading(tr("Language", "Язык"))
                    Picker(tr("Language", "Язык"), selection: Binding(get: { model.ru }, set: { save("ru", $0) })) {
                        Text("English").tag(false)
                        Text("Русский").tag(true)
                    }.modifier(VeyChoiceStyle())
                    Text(tr("Appearance and language apply only to this device.",
                            "Оформление и язык меняются только на этом устройстве."))
                        .font(.footnote).foregroundColor(.secondary)
                }
            }.frame(maxWidth: 580).padding(18).frame(maxWidth: .infinity)
        }
        .background(palette.base.ignoresSafeArea())
        .navigationTitle(tr("Appearance", "Оформление"))
        .navigationBarTitleDisplayMode(.large)
        .disabled(model.busy)
        .alert(tr("Could not save", "Не удалось сохранить"),
               isPresented: Binding(get: { selected && model.error != nil }, set: { if !$0 && selected { model.error = nil } })) {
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

private struct VeyAccessTarget: Identifiable {
    let id = UUID()
    let host: VeyHost
    let fingerprint: String?
    let saved: Bool
    let shared: Bool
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
    @State private var access: VeyAccessTarget?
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
    @Environment(\.dynamicTypeSize) private var typeSize

    private var activeTab: Binding<Int> {
        Binding(get: { model.syncPage ? 1 : (appearance ? 2 : 0) }, set: { newValue in
            appearance = newValue == 2
            model.syncPage = newValue == 1
        })
    }

    var body: some View {
        TabView(selection: activeTab) {
            NavigationView {
                serverPage
            }
            .navigationViewStyle(.stack)
            .tabItem { Label(servers, systemImage: "server.rack") }
            .tag(0)
            NavigationView {
                VeySync(model: model)
                    .background(palette.base.ignoresSafeArea())
                    .navigationTitle(syncTitle)
                    .navigationBarTitleDisplayMode(.large)
            }
            .navigationViewStyle(.stack)
            .tabItem { Label(syncTitle, systemImage: "icloud") }
            .tag(1)
            NavigationView {
                VeyAppearance(model: model, selected: appearance && !model.syncPage)
            }
            .navigationViewStyle(.stack)
            .tabItem { Label(model.tr("Appearance", "Оформление"), systemImage: "paintpalette") }
            .tag(2)
        }
        .onChange(of: model.syncPage) { if $0 { appearance = false } }
        .tint(palette.accent)
        .preferredColorScheme(model.dark ? .dark : .light)
        .environment(\.locale, Locale(identifier: model.ru ? "ru" : "en"))
        #if targetEnvironment(simulator)
        .task {
            if ProcessInfo.processInfo.environment["VEYSHELL_PREVIEW_SCREEN"] == "appearance-ru" {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                if !Task.isCancelled {
                    model.ru = true
                    activeTab.wrappedValue = 2
                }
            }
        }
        #endif
        .sheet(item: $editor, onDismiss: { model.error = nil }) { target in
            VeyHostEditor(model: model, host: target.original) {
                search = ""
                liveOnly = false
                collapsed.removeAll()
                editor = nil
            }
        }
        .sheet(item: $access, onDismiss: { model.error = nil }) { target in
            VeyHostAccess(model: model, target: target)
        }
    }

    private var errorVisible: Binding<Bool> {
        Binding(get: { model.error != nil && editor == nil && access == nil && !appearance && !model.syncPage },
                set: { if !$0 && editor == nil && access == nil && !appearance && !model.syncPage { model.error = nil } })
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
            ToolbarItem(placement: .navigationBarLeading) {
                if model.linked {
                    Button { model.syncPage = true } label: {
                        Image(systemName: model.syncConflict || model.syncError != nil ? "exclamationmark.icloud" :
                                (model.autoBusy || model.dirty ? "icloud.and.arrow.up" : "checkmark.icloud"))
                    }.accessibilityLabel(syncTitle)
                }
            }
            ToolbarItem(placement: .navigationBarTrailing) {
                if model.busy {
                    ProgressView()
                } else if !model.hosts.isEmpty {
                    Button { addServer() } label: {
                        Image(systemName: "plus.circle.fill").font(.title2)
                    }.accessibilityLabel(addTitle)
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
                    model.call("remove", host.profile)
                }
                Button(model.tr("Cancel", "Отмена"), role: .cancel) {}
            } message: { host in
                Text(veyAddress(host) + "\n" + model.tr("The profile and saved credentials will be removed. Sync may also remove them on other devices.",
                    "Профиль и данные входа будут удалены. При синхронизации они могут удалиться и на других устройствах."))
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
            Text(model.tr("Open an SSH terminal and browse files over SFTP. No account needed.",
                          "Работайте в терминале SSH и с файлами по SFTP. Аккаунт не нужен."))
                .font(.body).foregroundColor(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Button { addServer() } label: {
                Label(addTitle, systemImage: "plus").font(.headline)
                    .frame(maxWidth: .infinity, minHeight: 28)
                    .foregroundColor(palette.onAccent)
            }
            .buttonStyle(.borderedProminent).controlSize(.large)
            .buttonBorderShape(.roundedRectangle(radius: 16))
            .padding(.top, 12)
            Button { model.syncPage = true } label: {
                HStack(spacing: 12) {
                    Image(systemName: model.linked ? "icloud" : "qrcode")
                        .font(.title2).foregroundColor(palette.accent)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(model.linked ? syncTitle : model.tr("Already using VeyShell?", "Уже есть VeyShell?"))
                            .font(.headline)
                        Text(model.linked ? model.tr("Manage vault", "Управление хранилищем") :
                                model.tr("Link this device by QR code", "Свяжите устройства по QR-коду"))
                            .font(.subheadline).foregroundColor(.secondary)
                    }.multilineTextAlignment(.leading)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").font(.caption.bold()).foregroundColor(.secondary)
                }
                .padding(16).background(palette.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            }.buttonStyle(.plain)
        }
        .multilineTextAlignment(.center)
    }

    private func addServer() {
        editor = VeyEditorTarget(original: nil)
    }

    private var filters: some View {
        Picker(model.tr("Show servers", "Показать серверы"), selection: $liveOnly) {
            Text(model.tr("All · ", "Все · ") + String(model.hosts.count)).tag(false)
            Text(model.tr("Active · ", "Активные · ") + String(model.sessions.count)).tag(true)
        }
        .modifier(VeyChoiceStyle())
        .onChange(of: liveOnly) { _ in collapsed.removeAll() }
        .listRowBackground(Color.clear)
        .listRowInsets(EdgeInsets())
        .listRowSeparator(.hidden)
    }

    private var list: some View {
        let sections = groups
        return List {
            filters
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
                    .padding(.horizontal, 9).padding(.vertical, 4)
                    .foregroundColor(palette.accent).background(palette.accent.opacity(0.12), in: Capsule())
            }
            .frame(minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .textCase(nil)
        .accessibilityValue(hidden ? model.tr("Collapsed", "Свернуто") : model.tr("Expanded", "Развернуто"))
    }

    private func connect(_ host: VeyHost, files: Bool) {
        var args = host.profile
        args["sftp"] = files
        model.call("connect", args)
    }

    private func row(_ host: VeyHost) -> some View {
        let live = model.sessions.contains(host.id)
        let offline = model.offline.contains(host.id)
        return HStack(spacing: 0) {
            Button { connect(host, files: false) } label: {
                HStack(spacing: model.compact ? 8 : 12) {
                    if !typeSize.isAccessibilitySize {
                        VeyHostBadge(palette: palette, live: live, compact: model.compact)
                    }
                    VStack(alignment: .leading, spacing: model.compact ? 2 : 5) {
                        Text(verbatim: host.name).font(model.compact ? .subheadline.bold() : .headline)
                            .lineLimit(typeSize.isAccessibilitySize ? nil : 2)
                        Text(verbatim: veyAddress(host))
                            .font(.system(.caption, design: .monospaced))
                            .foregroundColor(live ? palette.accent : .secondary)
                            .lineLimit(typeSize.isAccessibilitySize ? nil : 1)
                            .truncationMode(.middle)
                        if offline {
                            Label(model.tr("Disconnected", "Отключён"), systemImage: "bolt.slash")
                                .font(.caption).foregroundColor(.secondary)
                        } else if typeSize.isAccessibilitySize && live {
                            Label(model.tr("Connected", "Подключён"), systemImage: "terminal.fill")
                                .font(.caption).foregroundColor(palette.accent)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .frame(minHeight: model.compact ? 44 : 52).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(live ? model.tr("Connected", "Подключён") : model.tr("Disconnected", "Отключён"))
            .accessibilityHint(offline ? model.tr("Reconnect over SSH", "Переподключиться по SSH")
                                       : model.tr("Open SSH terminal", "Открыть терминал SSH"))
            if !typeSize.isAccessibilitySize && !model.compact {
                Button { connect(host, files: true) } label: {
                    Image(systemName: "folder").frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("SFTP · " + host.name)
            }
            Menu {
                hostActions(host)
            } label: {
                Image(systemName: "ellipsis").frame(width: 44, height: 44).contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .accessibilityLabel(model.tr("Actions for ", "Действия для ") + host.name)
        }
        .listRowInsets(EdgeInsets(top: model.compact ? 1 : 8, leading: 14,
                                 bottom: model.compact ? 1 : 8, trailing: 4))
        .contextMenu {
            hostActions(host)
        }
        .swipeActions(edge: .leading) {
            filesButton(host).tint(palette.second)
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            deleteButton(host)
            editButton(host).tint(palette.accent)
        }
    }

    @ViewBuilder
    private func hostActions(_ host: VeyHost) -> some View {
        let offline = model.offline.contains(host.id)
        Button { connect(host, files: false) } label: {
            Label(offline ? model.tr("Reconnect", "Переподключиться") : "SSH", systemImage: "terminal")
        }
        if offline {
            Button { model.call("lastOutput", host.profile) } label: {
                Label(model.tr("Last terminal output", "Последний вывод терминала"), systemImage: "clock")
            }
        }
        filesButton(host)
        Button {
            model.call("route", host.profile)
        } label: {
            Label(model.tr("Proxy & jump hosts", "Прокси и переходы SSH"), systemImage: "point.3.connected.trianglepath.dotted")
        }
        Button {
            model.call("hostAccess", host.profile) { result in
                guard let info = result as? [String: Any], let saved = info["saved"] as? Bool,
                      let shared = info["shared"] as? Bool else {
                    model.error = model.tr("Cannot read SSH details.", "Не удалось получить сведения SSH.")
                    return
                }
                access = VeyAccessTarget(host: host, fingerprint: info["fingerprint"] as? String,
                                         saved: saved, shared: shared)
            }
        } label: {
            Label(model.tr("Credentials & fingerprint", "Данные входа и отпечаток"), systemImage: "key")
        }
        editButton(host)
        deleteButton(host)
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

@MainActor
private struct VeyHostAccess: View {
    @ObservedObject var model: VeyModel
    let target: VeyAccessTarget
    @Environment(\.dismiss) private var dismiss
    @State private var confirming = false

    private var current: Bool {
        model.hosts.contains(target.host) && (model.linked && model.syncSecrets) == target.shared
    }

    private var effect: String {
        let local = model.tr("The profile and trusted fingerprint stay on this device. The next connection will ask for a password or key.",
                             "Профиль и доверенный отпечаток сохранятся. При следующем подключении потребуется пароль или ключ.")
        if !target.shared { return local }
        return local + "\n\n" + model.tr("Sync may also delete these credentials on your other devices.",
                                         "При синхронизации эти данные входа могут удалиться и на других устройствах.")
    }

    var body: some View {
        let palette = VeyHomePalette(dark: model.dark, id: model.palette)
        return NavigationView {
            List {
                Section {
                    Text(verbatim: target.host.name).font(.headline)
                    Text(verbatim: veyAddress(target.host))
                        .font(.system(.subheadline, design: .monospaced)).textSelection(.enabled)
                }.listRowBackground(palette.surface)
                if current {
                    Section {
                        if let fingerprint = target.fingerprint {
                            Text(verbatim: fingerprint)
                                .font(.system(.subheadline, design: .monospaced))
                                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                        } else {
                            Text(model.tr("Verify the fingerprint on the first connection.",
                                          "При первом подключении потребуется сверить отпечаток."))
                        }
                    } header: {
                        Text(model.tr("Host key fingerprint", "Отпечаток ключа сервера"))
                    }.listRowBackground(palette.surface)
                    Section {
                        if target.saved {
                            Button(role: .destructive) { confirming = true } label: {
                                Label(model.tr("Forget credentials", "Забыть данные входа"), systemImage: "key")
                            }
                            .confirmationDialog(model.tr("Forget credentials?", "Забыть данные входа?"),
                                                isPresented: $confirming, titleVisibility: .visible) {
                                Button(model.tr("Forget", "Забыть"), role: .destructive) {
                                    var args = target.host.profile
                                    args["shared"] = target.shared
                                    model.call("forgetCredentials", args) { _ in dismiss() }
                                }
                                Button(model.tr("Cancel", "Отмена"), role: .cancel) {}
                            } message: { Text(veyAddress(target.host) + "\n\n" + effect) }
                        } else {
                            Text(model.tr("No credentials saved on this device.", "На устройстве нет сохранённых данных входа."))
                        }
                    } header: {
                        Text(model.tr("Sign-in", "Вход"))
                    } footer: {
                        if target.saved { Text(effect) }
                    }.listRowBackground(palette.surface)
                } else {
                    Text(model.tr("The server or sync settings changed. Close this sheet and reopen it.",
                                  "Профиль или настройки синхронизации изменились. Откройте сведения заново."))
                        .listRowBackground(palette.surface)
                }
            }
            .listStyle(.insetGrouped)
            .modifier(VeyListBackground(palette: palette))
            .navigationTitle(model.tr("SSH access", "Доступ по SSH"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    if model.busy { ProgressView() }
                    else { Button(model.tr("Done", "Готово")) { dismiss() } }
                }
            }
        }
        .navigationViewStyle(.stack)
        .tint(palette.accent)
        .preferredColorScheme(model.dark ? .dark : .light)
        .disabled(model.busy)
        .interactiveDismissDisabled(model.busy)
        .alert(model.tr("VeyShell error", "Ошибка VeyShell"),
               isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("OK") { model.error = nil }
        } message: { Text(model.error ?? "") }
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

    private enum Field: Hashable {
        case host, user, port, name, group

        var symbol: String {
            switch self {
            case .host: return "server.rack"
            case .user: return "person"
            case .port: return "number"
            case .name: return "tag"
            case .group: return "folder"
            }
        }

        var next: Field? {
            switch self {
            case .host: return .user
            case .user: return .port
            case .port: return .name
            case .name: return .group
            case .group: return nil
            }
        }
    }

    @FocusState private var focused: Field?

    private var connection: some View {
        Section {
            field(.host, model.tr("Host or IP", "Хост или IP"), $draft.host, keyboard: .asciiCapable)
            field(.user, model.tr("Username", "Пользователь"), $draft.user)
            field(.port, model.tr("Port", "Порт"), $draft.port, keyboard: .numberPad)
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

    var body: some View {
        NavigationView {
            Form {
                connection
                Section {
                    field(.name, model.tr("Name (optional)", "Имя (необязательно)"), $draft.name)
                    HStack {
                        field(.group, model.tr("Group", "Группа"), $draft.group)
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
                                Label(model.tr("Choose group", "Выбрать группу"), systemImage: "chevron.down.circle")
                                    .labelStyle(.iconOnly).frame(width: 44, height: 44)
                            }.buttonStyle(.borderless)
                        }
                    }
                } header: {
                    Text(model.tr("Profile", "Профиль"))
                }.listRowBackground(palette.surface)
            }
            .modifier(VeyListBackground(palette: palette))
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItemGroup(placement: .keyboard) {
                    if focused == .port {
                        Button(model.tr("Next", "Далее")) { focused = .name }
                    }
                    Spacer()
                    Button(model.tr("Done", "Готово")) { focused = nil }
                }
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

    private func field(_ id: Field, _ label: String, _ text: Binding<String>, keyboard: UIKeyboardType = .default) -> some View {
        HStack(spacing: 12) {
            Image(systemName: id.symbol).foregroundColor(palette.accent)
                .frame(width: 24).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(label).font(.caption).foregroundColor(.secondary).accessibilityHidden(true)
                TextField(label, text: text)
                    .textInputAutocapitalization(.never).disableAutocorrection(true)
                    .keyboardType(keyboard).frame(minHeight: 28)
                    .focused($focused, equals: id)
                    .submitLabel(id.next == nil ? .done : .next)
                    .onSubmit { focused = id.next }
            }
        }
        .padding(.vertical, 3)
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
        model.call("save", ["original": original?.profile ?? [:], "id": original?.id ?? "", "name": name, "host": fields.host,
                            "group": fields.group, "port": port, "user": fields.user]) { _ in
            onSave()
        }
    }
}
