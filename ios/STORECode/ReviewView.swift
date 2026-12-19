import SwiftUI

struct PriorityBadge: View {
  let level: String
  private var tint: Color {
    switch level {
    case "High": .red
    case "Medium": .orange
    default: .secondary
    }
  }
  var body: some View {
    Text(level).font(.caption.weight(.semibold)).foregroundStyle(tint)
      .padding(.horizontal, 7).padding(.vertical, 3)
      .background(tint.opacity(0.14), in: Capsule())
      .fixedSize()
      .accessibilityLabel("\(level) priority")
  }
}

private struct ReviewDestination: Hashable {
  let project: UInt64
  let path: String
  let since: Bool
  let block: Int?
}

struct ReviewView: View {
  @EnvironmentObject private var session: Session
  @State private var mode = 0
  @State private var markingAll = false
  @State private var confirmedRevision: UInt64 = 0
  var body: some View {
    if let snapshot = session.state {
      queue(snapshot)
        .navigationDestination(for: ReviewDestination.self) { item in
          DiffView(project: item.project, path: item.path, since: item.since, block: item.block)
        }
    }
  }

  private func queue(_ snapshot: Snapshot) -> some View {
    List {
      Picker("Scope", selection: $mode) {
        Text("Focus").tag(0)
        Text("Pending").tag(1)
        Text("All changes").tag(2)
      }.pickerStyle(.segmented).listRowBackground(Color.clear)
      if let warning = snapshot.warning { Text(warning).foregroundStyle(.orange) }
      if snapshot.loading {
        ProgressView("Reading changes…")
      } else if let review = snapshot.review {
        Section("\(snapshot.current?.branch ?? "") · \(snapshot.base.prefix(8))") {
          if mode == 0 {
            let steps = review.pendingFocus
            ForEach(steps) { pick in
              NavigationLink(
                value: ReviewDestination(
                  project: snapshot.active, path: pick.path, since: true, block: pick.block)
              ) {
                VStack(alignment: .leading, spacing: 6) {
                  HStack {
                    FileLabel(path: pick.path)
                    Spacer()
                    if let level = pick.priority
                      ?? review.files.first(where: { $0.path == pick.path })?.priority
                    {
                      PriorityBadge(level: level)
                    }
                  }
                  if let note = pick.agentNote {
                    Text(note).font(.subheadline).foregroundStyle(.secondary).lineLimit(3)
                  }
                }.padding(.vertical, 4)
              }
            }
            if steps.isEmpty {
              Text(
                review.pending.isEmpty
                  ? "All caught up."
                  : "No decisions left in Focus. See Pending for the remaining files."
              ).foregroundStyle(.secondary)
            }
          } else {
            let files = mode == 2 ? review.files : review.pending
            if files.isEmpty { Text("All caught up.").foregroundStyle(.secondary) }
            ForEach(files) { file in
              NavigationLink(
                value: ReviewDestination(
                  project: snapshot.active, path: file.path, since: mode != 2, block: nil)
              ) {
                VStack(alignment: .leading, spacing: 6) {
                  FileLabel(path: file.path)
                  HStack {
                    Text(file.markable ? file.status : file.kind)
                    PriorityBadge(level: file.priority)
                    Spacer()
                    Text("+\(file.added)").foregroundStyle(.green)
                    Text("−\(file.removed)").foregroundStyle(.red)
                  }.font(.caption.monospacedDigit())
                }.padding(.vertical, 4)
              }
            }
          }
        }
      }
    }
    .navigationTitle("Review")
    .toolbar {
      Menu {
        Button("Mark all files reviewed") {
          confirmedRevision = snapshot.revision
          markingAll = true
        }.disabled(
          session.marking || snapshot.loading || snapshot.review?.pending.isEmpty != false)
      } label: {
        Image(systemName: "ellipsis.circle")
      }
    }
    .confirmationDialog("Mark all pending versions reviewed?", isPresented: $markingAll) {
      Button("Mark all reviewed") {
        Task {
          await session.send(
            Command(op: "markAll", project: snapshot.active, revision: confirmedRevision))
        }
      }
    }
  }
}

struct DiffView: View {
  let project: UInt64
  let path: String
  let since: Bool
  let block: Int?
  @EnvironmentObject private var session: Session
  @Environment(\.dismiss) private var dismiss
  @State private var diff: Diff?
  @State private var complete = false
  @State private var line: Int?
  @State private var note = ""
  @State private var comments = [String]()
  @State private var failure: String?

  private var focus: Diff.Block? {
    guard !complete, let block, let diff, diff.blocks.indices.contains(block) else { return nil }
    return diff.blocks[block]
  }
  private var change: Change? { session.state?.review?.files.first { $0.path == path } }
  private var priority: String? {
    guard let block, !complete else { return nil }
    return session.state?.review?.focus.first { $0.path == path && $0.block == block }?.priority
  }
  private var stale: Bool { session.state?.revision != diff?.revision }
  private func load() async {
    do {
      diff = try await session.read(
        Command(op: "diff", project: project, path: path, since: since), as: Diff.self)
      failure = nil
    } catch { failure = error.localizedDescription }
  }
  var body: some View {
    VStack(spacing: 0) {
      if let failure {
        Text(failure).padding()
      } else if let diff {
        if stale {
          Button("Review changed · Reload") { Task { await load() } }
            .disabled(!comments.isEmpty).padding(8)
        }
        if let block {
          Button(complete ? "Focus on step \(block+1)" : "Show continuous diff") {
            complete.toggle()
          }
          .padding(8)
        }
        if let note = diff.note { Text(note).padding() }
        let first = max(0, (focus?.first ?? 0) - 3)
        let end = min(diff.lines.count, (focus?.last ?? diff.lines.count) + 4)
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 0) {
            if let focus, !stale, !focus.notes.isEmpty {
              VStack(alignment: .leading, spacing: 4) {
                Text("Agent note").font(.caption.bold()).foregroundStyle(Color.accentColor)
                ForEach(focus.notes.indices, id: \.self) { index in
                  Text(focus.notes[index]).font(.subheadline)
                }
              }
              .frame(maxWidth: .infinity, alignment: .leading).padding()
            }
            ForEach(first..<max(first, end), id: \.self) { index in
              let row = diff.lines[index]
              DiffRow(row: row).contentShape(Rectangle()).onTapGesture {
                if !stale { line = row.new }
              }
            }
          }
        }
        actions(diff)
      } else {
        ProgressView()
      }
    }
    .navigationTitle((path as NSString).lastPathComponent)
    .safeAreaInset(edge: .top, spacing: 0) {
      if let change {
        HStack {
          PriorityBadge(level: priority ?? change.priority)
          Text(change.markable ? change.status : change.kind).font(.caption).foregroundStyle(
            .secondary)
          Spacer()
          Text("+\(change.added)").foregroundStyle(.green)
          Text("−\(change.removed)").foregroundStyle(.red)
        }.font(.caption.monospacedDigit()).padding(.horizontal).padding(.vertical, 6)
      }
    }
    .toolbar {
      NavigationLink {
        SourceView(location: .computer(project, path))
      } label: {
        Image(systemName: "doc.text")
      }
      Button {
        Task { await session.send(Command(op: "open", project: project, path: path)) }
      } label: {
        Image(systemName: "desktopcomputer")
      }
    }
    .task { await load() }
    .alert(
      "Comment on line \(line ?? 0)",
      isPresented: Binding(get: { line != nil }, set: { if !$0 { line = nil } })
    ) {
      TextField("What should change?", text: $note)
      Button("Add") {
        if let line, !note.isEmpty { comments.append("\(path):\(line) - \(note)") }
        note = ""
      }
      Button("Cancel", role: .cancel) { note = "" }
    }
  }

  @ViewBuilder func actions(_ diff: Diff) -> some View {
    HStack {
      if !comments.isEmpty {
        Menu("Comments (\(comments.count))") {
          ForEach(session.state?.dock.agents ?? []) { agent in
            Button("Send to \(agent.name)") {
              Task {
                if await session.send(
                  Command(
                    op: "message", project: project, revision: diff.revision, name: agent.name,
                    body: comments.joined(separator: "\n")))
                {
                  comments.removeAll()
                }
              }
            }.disabled(stale)
          }
          Button("Discard comments", role: .destructive) { comments.removeAll() }
        }
      } else {
        Text("Tap a new line to comment").font(.caption).foregroundStyle(.secondary)
      }
      Spacer()
      if let change, change.markable {
        Button(change.status == "Reviewed" ? "Reopen" : "Reviewed") {
          Task {
            if await session.send(
              Command(op: "mark", project: project, path: path, revision: diff.revision))
            {
              dismiss()
            }
          }
        }.buttonStyle(.borderedProminent).disabled(session.marking || stale || !comments.isEmpty)
      }
    }.padding()
  }
}

struct DiffRow: View {
  let row: Diff.Line
  var body: some View {
    let added = row.kind == "added"
    let removed = row.kind == "removed"
    let tint: Color = added ? .green : (removed ? .red : (row.kind == "header" ? .blue : .clear))
    HStack(alignment: .top, spacing: 5) {
      Text((row.new ?? row.old).map(String.init) ?? "").frame(width: 40, alignment: .trailing)
        .foregroundStyle(.secondary)
      Text(added ? "+" : (removed ? "−" : " ")).foregroundStyle(tint)
      Text(verbatim: row.text).frame(maxWidth: .infinity, alignment: .leading).textSelection(
        .enabled)
    }.font(.system(.caption, design: .monospaced)).padding(.vertical, 3).padding(.trailing, 8)
      .background(tint.opacity(0.14))
  }
}
