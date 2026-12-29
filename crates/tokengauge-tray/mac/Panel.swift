import SwiftUI

struct Panel: View {
    static let width: CGFloat = 356
    @ObservedObject var tray: Tray
    @State private var selected = ""
    @State private var screen: Screen = .usage
    @State private var hovered = ""
    @State private var tokenTab = ""
    @State private var range = ""
    private enum Screen { case usage, history, settings }

    private var data: Model { tray.model }
    private var row: Usage? { data.rows.first { $0.id == selected } ?? data.rows.first }
    private var overview: Bool { data.overview && data.rows.count > 1 && screen == .usage }
    private func text(_ key: String) -> String { data.text(key) }

    var body: some View {
        VStack(spacing: 0) {
            toolbar.padding(.horizontal, 14).frame(height: 44)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 13) {
                    if screen == .settings {
                        settings
                    } else if let row = row {
                        if screen == .history {
                            history(row.history)
                        } else if overview {
                            ForEach(data.rows) { provider in
                                if provider.id != data.rows.first?.id { Divider() }
                                summary(provider)
                            }
                        } else {
                            details(row)
                        }
                    } else {
                        VStack(spacing: 6) {
                            Text(text("No usage data yet")).font(.headline)
                            Text(text("Sign in with `codex` or `claude`, then refresh."))
                                .foregroundColor(.secondary)
                        }
                        .frame(maxWidth: .infinity).padding(.vertical, 16)
                    }
                    ForEach(data.issues + (screen == .usage ? data.errors : []), id: \.self) {
                        Text($0).font(.callout).foregroundColor(.red).fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16).padding(.vertical, 14)
                .background(GeometryReader { proxy in
                    Color.clear
                        .onAppear { resize(proxy.size.height) }
                        .onChange(of: proxy.size.height) { resize($0) }
                })
            }
            .id("\(screen)-\(overview)-\(row?.id ?? "")")
        }
        .frame(width: Self.width)
        .onExitCommand { tray.popover.performClose(nil) }
    }

    private func resize(_ height: CGFloat) {
        guard height > 0 else { return }
        let size = NSSize(width: Self.width, height: min(600, max(150, ceil(height) + 46)))
        if tray.popover.contentSize != size { tray.popover.contentSize = size }
    }

    private func icon(_ symbol: String, _ label: String, active: Bool = false,
                      action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).frame(width: 24, height: 24).contentShape(Rectangle())
                .foregroundColor(active ? .accentColor : .secondary)
        }
        .buttonStyle(BorderlessButtonStyle()).help(label).accessibilityLabel(Text(label))
    }

    private func move(_ offset: Int) {
        let index = data.rows.firstIndex { $0.id == selected } ?? 0
        selected = data.rows[(index + offset + data.rows.count) % data.rows.count].id
    }

    private var toolbar: some View {
        HStack(spacing: 4) {
            if screen == .settings {
                Text(text("Settings")).font(.headline)
            } else if overview || row == nil {
                Text("TokenGauge").font(.headline)
            } else if let row = row {
                if data.rows.count > 1 {
                    if screen == .usage {
                        icon("square.grid.2x2", text("Overview")) { tray.act("overview", "true") }
                    }
                    icon("chevron.left", text("Previous provider")) { move(-1) }
                }
                mark(row.providerId)
                Text(row.name).font(.headline).lineLimit(1)
                if data.rows.count > 1 {
                    icon("chevron.right", text("Next provider")) { move(1) }
                }
            }
            Spacer(minLength: 0)
            if data.fetching {
                ProgressView().controlSize(.small).frame(width: 24)
            } else {
                icon("arrow.clockwise", row.flatMap { $0.hint.isEmpty ? nil : $0.hint } ?? text("Refresh")) {
                    tray.act("refresh")
                }
            }
            icon("clock", text("History"), active: screen == .history) {
                screen = screen == .history ? .usage : .history
            }
            icon("gearshape", text("Settings"), active: screen == .settings) {
                screen = screen == .settings ? .usage : .settings
            }
        }
    }

    private func mark(_ id: String?) -> some View {
        let image = id.flatMap { tray.marks[$0] }.map { Image(nsImage: $0) }
        return (image ?? Image(systemName: "gauge"))
            .resizable().scaledToFit().frame(width: 17, height: 17)
            .foregroundColor(.primary).accessibilityHidden(true)
    }

    private func provider(_ r: Usage) -> some View {
        HStack(spacing: 6) {
            if overview {
                Button {
                    selected = r.id
                    tray.act("overview", "false")
                } label: {
                    HStack(spacing: 4) {
                        mark(r.providerId)
                        Text(r.name).font(.headline)
                        Image(systemName: "chevron.right").font(.caption).foregroundColor(.secondary)
                    }
                }.buttonStyle(PlainButtonStyle()).fixedSize()
            }
            if let plan = r.plan {
                Text(plan).font(.callout).foregroundColor(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if r.stale { Text(text("stale")).font(.caption).foregroundColor(.orange) }
            Spacer(minLength: 0)
            icon(r.pinned ? "pin.fill" : "pin", text("Pin to bar"), active: r.pinned) {
                tray.act("pin", r.pin)
            }
            if r.canLaunch {
                icon("terminal", text("Start session")) { tray.act("launch", r.id) }
                    .disabled(data.launching)
            }
        }
    }

    private func summary(_ r: Usage) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            provider(r)
            ForEach(r.overview.indices, id: \.self) { i in
                let line = r.overview[i]
                VStack(alignment: .leading, spacing: 5) {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(line.label).fixedSize(horizontal: false, vertical: true)
                        Text(line.value).fontWeight(.medium).foregroundColor(tint(line.tone))
                            .opacity(line.fraction == nil || hovered == r.id || line.tone == "critical" ? 1 : 0)
                            .layoutPriority(1)
                        Spacer(minLength: 0)
                        Text(line.reset).font(.callout).foregroundColor(.secondary)
                            .lineLimit(1).frame(maxWidth: 130, alignment: .trailing)
                    }
                    if let fraction = line.fraction { track(fraction, line.tone, line.marker) }
                }.help(line.tooltip)
            }
        }
        .contentShape(Rectangle())
        .onHover { inside in
            if inside { hovered = r.id } else if hovered == r.id { hovered = "" }
        }
    }

    private func tint(_ tone: String) -> Color {
        switch tone {
        case "critical": return .red
        case "warn": return .orange
        case "good": return .green
        case "dim": return .secondary
        default: return .primary
        }
    }

    private func track(_ fraction: Double, _ tone: String, _ marker: Double? = nil) -> some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(Color.secondary.opacity(0.18))
                Capsule().fill(tint(tone)).frame(width: geo.size.width * min(1, max(0, fraction)))
            }.overlay(GeometryReader { proxy in
                if let marker = marker {
                    Rectangle().fill(Color.primary.opacity(0.7)).frame(width: 1.5, height: 9)
                        .offset(x: (proxy.size.width - 1.5) * min(1, max(0, marker)), y: -2)
                }
            })
        }.frame(height: 5)
    }

    private func details(_ r: Usage) -> some View {
        let tab = r.tabs.first { $0.value == tokenTab } ?? r.tabs.first
        return VStack(alignment: .leading, spacing: 12) {
            provider(r)
            ForEach(r.panel.indices, id: \.self) { i in
                let group = r.panel[i]
                let tabbed = r.tabs.contains { $0.value == group.id }
                if !tabbed || group.id == tab?.value {
                    if i > 0 { Divider() }
                    HStack {
                        Text(tabbed ? tab?.heading ?? group.title : group.title)
                            .font(.caption.weight(.semibold)).foregroundColor(.secondary)
                        if tabbed {
                            Spacer()
                            Picker("", selection: Binding(get: { tab?.value ?? "" }, set: { tokenTab = $0 })) {
                                ForEach(r.tabs, id: \.value) { Text($0.label).tag($0.value) }
                            }.labelsHidden().pickerStyle(SegmentedPickerStyle()).fixedSize()
                        }
                    }
                    if let note = group.note { Text(note).font(.callout).foregroundColor(.secondary) }
                    ForEach(group.rows.indices, id: \.self) { index in
                        reading(group.rows[index], group.kind)
                    }
                }
            }
            if !r.updated.isEmpty {
                Text(r.updated).font(.caption).foregroundColor(.secondary)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
    }

    @ViewBuilder func reading(_ r: Reading, _ kind: SectionKind) -> some View {
        switch kind {
        case .meters:
            meter(r)
        case .bars:
            line(r)
                .padding(.horizontal, 6).padding(.vertical, 3)
                .background(GeometryReader { proxy in
                    Color.secondary.opacity(0.10)
                        .overlay(Color.accentColor.opacity(0.22)
                            .frame(width: proxy.size.width * min(1, max(0, r.fraction ?? 0))),
                            alignment: .leading)
                })
                .clipShape(RoundedRectangle(cornerRadius: 4))
        case .rows:
            line(r)
        }
    }

    private func line(_ r: Reading) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 5) {
            Text(r.label).truncationMode(.middle)
            Spacer(minLength: 0)
            Text(r.value).layoutPriority(2)
            if !r.badge.isEmpty { Text(r.badge).foregroundColor(tint(r.badge_tone)) }
            if !r.suffix.isEmpty {
                Text("· " + r.suffix).foregroundColor(.secondary).layoutPriority(1)
            }
        }
        .lineLimit(1)
        .font(.system(size: 12, weight: r.emphasized ? .semibold : .regular).monospacedDigit())
        .help(r.tooltip.isEmpty ? [r.label, r.value, r.badge, r.suffix].joined(separator: " ") : r.tooltip)
    }

    private func meter(_ r: Reading) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .firstTextBaseline) {
                Text(r.label).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                Text(r.value).layoutPriority(1)
            }.font(.system(size: 13, weight: .semibold).monospacedDigit())
            if !r.segments.isEmpty {
                GeometryReader { proxy in
                    let width = max(0, proxy.size.width - 3 * CGFloat(r.segments.count - 1))
                    HStack(spacing: 3) {
                        ForEach(r.segments.indices, id: \.self) { i in
                            let part = r.segments[i]
                            track(part.fraction, part.tone).frame(width: width * part.width)
                        }
                    }
                }.frame(height: 5)
            } else if let fraction = r.fraction { track(fraction, r.tone) }
            if !r.footnote.isEmpty || !r.badge.isEmpty {
                HStack(alignment: .firstTextBaseline) {
                    Text(r.footnote).foregroundColor(.secondary)
                    Spacer(minLength: 0)
                    Text(r.badge).foregroundColor(tint(r.badge_tone))
                }.font(.callout)
            }
        }.help(r.tooltip)
    }

    @ViewBuilder private func history(_ history: History) -> some View {
        if let series = history.series.first(where: { $0.id == range }) ?? history.series.first {
            Picker(text("History"), selection: Binding(get: { series.id }, set: { range = $0 })) {
                ForEach(history.series) { Text($0.label).tag($0.id) }
            }.pickerStyle(SegmentedPickerStyle())
            Text(series.token_summary ?? "\(series.total_usd) · \(series.total_tokens) tokens · \(text("avg")) \(series.average_usd)")
                .font(.body.monospacedDigit())
            if series.empty {
                Text(text("Nothing spent in this range")).foregroundColor(.secondary)
            } else {
                GeometryReader { proxy in
                    HStack(alignment: .bottom, spacing: series.points.count > 31 ? 0 : 1) {
                        ForEach(series.points.indices, id: \.self) { i in
                            let point = series.points[i]
                            Rectangle().fill(point.tone == "critical" ? Color.red : Color.accentColor)
                                .opacity(point.partial ? 0.45 : 1)
                                .frame(height: point.fraction > 0 ? max(1, proxy.size.height * point.fraction) : 0)
                                .help("\(point.full_label) · \(point.usd) · \(point.tokens)")
                        }
                    }.frame(height: proxy.size.height, alignment: .bottom)
                }.frame(height: 130)
                HStack {
                    Text(series.points.first?.full_label ?? "")
                    Spacer()
                    Text(series.points.last?.full_label ?? "")
                }.font(.caption).foregroundColor(.secondary)
            }
            Text(([history.covers] + history.notes).joined(separator: " · "))
                .font(.callout).foregroundColor(.secondary)
        } else {
            Text(text("No history yet"))
        }
    }

    private func setting(_ key: String, _ value: Bool) -> Binding<Bool> {
        Binding(get: { value }, set: { tray.act(key, String($0)) })
    }

    private var settings: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(text("PROVIDERS")).font(.caption).foregroundColor(.secondary)
            ForEach(data.providers) { provider in
                Toggle(isOn: Binding(get: { data.enabled.contains(provider.id) }, set: {
                    tray.act($0 ? "enable" : "disable", provider.id)
                })) {
                    HStack { mark(provider.id); Text(provider.name) }
                }
            }
            Text(text("Local counts tokens from self-hosted models in Pi, Codex and OpenCode."))
                .font(.callout).foregroundColor(.secondary)
            Divider()
            Picker(text("PIN TO BAR"), selection: Binding(get: { data.primary }, set: { tray.act("pin", $0) })) {
                Text(text("Highest usage")).tag("highest")
                ForEach(data.providers.filter { data.enabled.contains($0.id) || $0.id == data.primary }) { Text($0.name).tag($0.id) }
            }
            Toggle(text("Active credential only"), isOn: setting("active_credential_only", data.active))
            Toggle(text("Split ALL PLANS bars"), isOn: setting("split_bars", data.split))
            Picker(text("ALL PLANS"), selection: Binding(get: { data.total }, set: { tray.act("plans_total", $0) })) {
                Text(text("Weighted")).tag("weighted")
                Text(text("Absolute")).tag("absolute")
            }
            Picker(text("Language"), selection: Binding(get: { data.language }, set: { tray.act("language", $0) })) {
                ForEach(["auto", "en", "fr"], id: \.self) { Text($0).tag($0) }
            }
        }
    }
}
