import RashyClient
import SwiftUI

/// History: tasks by day, each action with its six clocks
/// (See, Send, Think, Act, App, Check). 780 x 520.
struct HistoryView: View {
    static let contentSize = CGSize(width: 780, height: 520)
    @ObservedObject var state: AppState
    @ViewState var selection: String?
    @ViewState var query = ""

    var filtered: [TaskRecord] {
        Self.filter(state.tasks, matching: query)
    }

    private static func searchTerm(_ query: String) -> String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func filter(_ tasks: [TaskRecord], matching query: String) -> [TaskRecord] {
        let term = searchTerm(query)
        return term.isEmpty ? tasks : tasks.filter { $0.title.localizedCaseInsensitiveContains(term) }
    }

    var groups: [(String, [TaskRecord])] {
        let cal = Calendar.current
        var today: [TaskRecord] = [], yesterday: [TaskRecord] = [], earlier: [TaskRecord] = []
        for t in filtered {
            if cal.isDateInToday(t.started) { today.append(t) } else if cal.isDateInYesterday(t.started) { yesterday.append(t) } else { earlier.append(t) }
        }
        return [("Today", today), ("Yesterday", yesterday), ("Earlier", earlier)].filter { !$0.1.isEmpty }
    }

    static func detailTask(from tasks: [TaskRecord], matching query: String, selection: String?) -> TaskRecord? {
        let visible = filter(tasks, matching: query)
        return visible.first { $0.id == selection } ?? visible.first { $0.state != "active" } ?? visible.first
    }

    var body: some View {
        HStack(spacing: 0) {
            sidebar.frame(width: 230)
            Divider().overlay(P.hairline)
            if let t = Self.detailTask(from: state.tasks, matching: query, selection: selection) {
                detail(t)
            } else {
                let searching = !Self.searchTerm(query).isEmpty
                ShEmpty(searching ? "No tasks match your search" : "No tasks yet",
                        description: searching ? "Try a different search term." : "Tasks will appear here after you ask Rashy to do something.",
                        icon: searching ? "magnifyingglass" : "clock")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(P.surface)
            }
        }
        .tint(P.canopy)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            if selection == nil { selection = Self.detailTask(from: state.tasks, matching: query, selection: nil)?.id }
        }
    }

    private var sidebar: some View {
        VStack(spacing: 0) {
            ShInputGroup("Search tasks", text: $query, prompt: "Search tasks", icon: "magnifyingglass") {
                if !query.isEmpty {
                    Button {
                        query = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill").foregroundStyle(P.ink2)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Clear search")
                }
            }
            .padding(Theme.Space.s12)
            List(selection: $selection) {
                ForEach(groups, id: \.0) { g in
                    Section {
                        ForEach(g.1) { t in
                            row(t).tag(t.id).contextMenu { taskActions(t) }
                        }
                    } header: {
                        Text(g.0).foregroundStyle(P.ink2)
                    }
                }
            }
            .listStyle(.sidebar)
            .scrollContentBackground(.hidden)
        }
        .background(P.surfaceSunken)
    }

    func row(_ t: TaskRecord) -> some View {
        HStack(spacing: 8) {
            StepGlyph(status: t.state == "active" ? .active : t.landed ? .done : .failed)
            VStack(alignment: .leading, spacing: 1) {
                Text(t.title).font(T.body).foregroundStyle(P.ink).lineLimit(1)
                Text(t.started.formatted(date: .omitted, time: .shortened)).font(T.caption).foregroundStyle(P.ink3)
            }
            Spacer()
            Text(formatDuration(t.duration)).font(T.mono.monospacedDigit()).foregroundStyle(P.ink3)
        }
        .frame(height: 34)
        .accessibilityElement(children: .combine)
    }

    func detail(_ t: TaskRecord) -> some View {
        let scale = max(1, t.steps.map(\.totalMs).max() ?? 1)
        let waited = t.steps.compactMap(\.waitedMs).reduce(0, +)
        return ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(t.title).font(T.title).foregroundStyle(P.ink).accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 4)
                        taskBadge(t)
                    }
                    Text(meta(t, waited: waited)).font(T.caption).foregroundStyle(P.ink2)
                }
                if !t.notes.isEmpty {
                    Text(t.notes.joined(separator: " ")).font(T.body).foregroundStyle(P.ink2)
                        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: Theme.Radius.card).fill(P.surfaceSunken))
                }
                legend
                VStack(spacing: 0) {
                    ForEach(Array(t.steps.enumerated()), id: \.1.id) { i, s in
                        actionRow(i + 1, s, scale: scale)
                        if i < t.steps.count - 1 { ShSeparator() }
                    }
                }
                HStack(spacing: 8) {
                    Button("Replay in Dry-run") { replay(t) }.buttonStyle(ShButtonStyle(.outline))
                    Button("Copy log") {
                        copyLog(t)
                    }.buttonStyle(ShButtonStyle(.outline))
                }
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(P.surface)
    }

    @ViewBuilder private func taskActions(_ task: TaskRecord) -> some View {
        Button("Replay in Dry-run") { replay(task) }
        Button("Copy log") { copyLog(task) }
    }

    private func replay(_ task: TaskRecord) {
        state.mode = .dryRun
        state.ask(task.title, replay: true)
    }

    /// Plain-text log for History's Copy log: title and summary, notes, then
    /// one `line<TAB>seconds` row per action (or a line saying none ran).
    static func logText(for task: TaskRecord) -> String {
        let title = task.title.isEmpty ? "Task" : task.title
        var parts = [stateLabel(task)]
        if !task.isDryRun { parts.append(task.mode.capitalized) }
        parts.append("\(task.steps.count) actions")
        parts.append(String(format: "%.1f s", task.duration))
        let summary = parts.joined(separator: " · ")
        var sections = ["\(title)\n\(summary)"]
        let notes = task.notes.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        if !notes.isEmpty { sections.append(notes.joined(separator: "\n")) }
        if task.steps.isEmpty {
            sections.append("No actions ran.")
        } else {
            sections.append(task.steps.map { "\($0.line)\t\(String(format: "%.2f s", $0.totalMs / 1000))" }.joined(separator: "\n"))
        }
        return sections.joined(separator: "\n\n")
    }

    static func stateLabel(_ task: TaskRecord) -> String {
        if task.isDryRun { return "Dry run" }
        if task.landed { return "Done" }
        switch task.state {
        case "active": return "In progress"
        case "stopped": return "Stopped"
        case "failed", "error": return "Failed"
        default: return task.state.capitalized
        }
    }

    func copyLog(_ task: TaskRecord) {
        let log = Self.logText(for: task)
        let copied = state.pasteboard.writeText(log)
        state.toasts.show(ShToast(copied ? "Log copied" : "Could not copy the log",
                                  icon: copied ? "checkmark.circle" : "exclamationmark.circle"))
    }

    static func badge(for task: TaskRecord) -> (title: String, variant: ShBadge.Variant) {
        if task.isDryRun { return ("Dry run", .outline) }
        if task.landed { return ("Done", .default) }
        switch task.state {
        case "active": return ("In progress", .outline)
        case "stopped": return ("Stopped", .secondary)
        case "failed", "error": return ("Failed", .destructive)
        default: return (Self.stateLabel(task), .secondary)
        }
    }

    private func taskBadge(_ task: TaskRecord) -> ShBadge {
        let b = Self.badge(for: task)
        return ShBadge(b.title, variant: b.variant)
    }

    func meta(_ t: TaskRecord, waited: Double) -> String {
        let cal = Calendar.current
        let day = cal.isDateInToday(t.started) ? "Today" : cal.isDateInYesterday(t.started) ? "Yesterday"
            : t.started.formatted(.dateTime.day().month(.abbreviated))
        let mode: String = t.isDryRun ? "Dry run" : t.mode.capitalized
        var s = "\(day) \(t.started.formatted(date: .omitted, time: .shortened)) · \(mode) · \(t.steps.count) actions · \(String(format: "%.1f s", t.duration))"
        if waited > 0 { s += String(format: ", %.1f s of it waiting for you", waited / 1000) }
        return s
    }

    static let clockNames = ["See", "Send", "Think", "Act", "App", "Check"]
    static let clockColors: [Color] = [P.ink3, P.ink3.opacity(0.5), P.canopy, P.canopy.opacity(0.6), P.sky, P.sky.opacity(0.45)]

    var legend: some View {
        HStack(spacing: 12) {
            ForEach(0..<6) { i in
                HStack(spacing: 4) {
                    Rectangle().fill(Self.clockColors[i]).frame(width: 8, height: 8)
                    Text(Self.clockNames[i]).font(T.caption).foregroundStyle(P.ink2)
                }
            }
            HStack(spacing: 4) {
                Hatch().frame(width: 8, height: 8).clipShape(Rectangle())
                Text("Waited for you").font(T.caption).foregroundStyle(P.ink2)
            }
        }
        .accessibilityHidden(true)
    }

    func actionRow(_ n: Int, _ s: Step, scale: Double) -> some View {
        let values = [s.see, s.send, s.think, s.act, s.app, s.check].map { $0 ?? 0 }
        let width: Double = 190
        return HStack(spacing: 10) {
            Text("\(n)").font(T.mono).foregroundStyle(P.ink3).frame(width: 16, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                Text(s.line).font(T.mono).foregroundStyle(P.ink).lineLimit(1)
                Text(s.text).font(T.caption).foregroundStyle(P.ink3).lineLimit(1)
            }
            .frame(width: 170, alignment: .leading)
            Image(systemName: s.ok ? "checkmark" : "xmark").font(.system(size: 9, weight: .bold)).foregroundStyle(s.ok ? P.canopy : P.cutaway)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 1) {
                    ForEach(0..<6) { i in
                        let w = max(0, values[i] / scale * width)
                        if w > 0 {
                            if i == 3, let waited = s.waitedMs, waited > 0 {
                                let ww = min(w, waited / scale * width)
                                HStack(spacing: 0) {
                                    Rectangle().fill(Self.clockColors[3]).frame(width: max(1, w - ww))
                                    Hatch().frame(width: ww).clipShape(Rectangle())
                                }
                            } else {
                                Rectangle().fill(Self.clockColors[i]).frame(width: max(1.5, w))
                            }
                        }
                    }
                }
                .frame(width: width, height: 10, alignment: .leading)
                if let waited = s.waitedMs, waited > 0 {
                    Text(String(format: "waited %.1f s for you", waited / 1000)).font(.system(size: 9.5)).foregroundStyle(P.ink2)
                }
            }
            .help(zip(Self.clockNames, values).map { "\($0) \(Int($1)) ms" }.joined(separator: "  "))
            Spacer()
            Text(String(format: "%.2f s", s.totalMs / 1000)).font(T.monoStrong.monospacedDigit()).foregroundStyle(P.ink)
                .fixedSize().frame(width: 58, alignment: .trailing)
        }
        .padding(.vertical, 9)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Action \(n), \(s.text), \(String(format: "%.1f", s.totalMs / 1000)) seconds: think \(Int(s.think ?? 0)) milliseconds, act \(Int(s.act ?? 0))")
    }
}

/// Amber diagonal stripes for time spent waiting on a confirmation.
struct Hatch: View {
    var body: some View {
        Canvas { ctx, size in
            ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .color(P.hold.opacity(0.25)))
            var x: CGFloat = -size.height
            while x < size.width {
                var p = Path()
                p.move(to: CGPoint(x: x, y: size.height))
                p.addLine(to: CGPoint(x: x + size.height, y: 0))
                ctx.stroke(p, with: .color(P.hold), lineWidth: 1.6)
                x += 4
            }
        }
    }
}
