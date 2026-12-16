import SwiftUI

struct FilesView: View {
  let snapshot: Snapshot
  @SceneStorage private var stored: Data
  @State private var tree: FolderTree?
  @State private var loadedRevision: UInt64?
  @State private var rows = [FolderTree.Row]()
  @State private var opened = Set<String>()
  @State private var query = ""
  @State private var selected: String?
  @State private var priorities = [String: String]()

  init(snapshot: Snapshot) {
    self.snapshot = snapshot
    // Project IDs are unique to a particular computer and open checkout.
    _stored = SceneStorage(wrappedValue: Data(), "open-folders-\(snapshot.active)")
  }

  private var searching: Bool { !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

  private func updateFolders(_ next: Set<String>) {
    opened = next
    stored = (try? JSONEncoder().encode(next)) ?? Data()
    rows = tree?.visible(opened: next) ?? []
  }

  private func toggle(_ row: FolderTree.Row) {
    var next = opened
    if next.remove(row.path) == nil { next.insert(row.path) }
    updateFolders(next)
  }

  var body: some View {
    List {
      Section {
        ForEach(rows) { row in
          if row.folder {
            let expanded = searching || opened.contains(row.path)
            Button {
              toggle(row)
            } label: {
              FolderLine(row: row, expanded: expanded)
            }
            .buttonStyle(.plain)
            .allowsHitTesting(!searching)
            .accessibilityLabel(row.label)
            .accessibilityValue("\(expanded ? "Expanded" : "Collapsed"), \(row.changed) changes")
          } else {
            NavigationLink {
              Group {
                if row.opensDiff {
                  DiffView(project: snapshot.active, path: row.path, since: false, block: nil)
                } else {
                  SourceView(location: .computer(snapshot.active, row.path))
                }
              }.onAppear { selected = row.path }
            } label: {
              FileLine(row: row, priority: priorities[row.path])
            }
            .listRowBackground(selected == row.path ? Color.accentColor.opacity(0.15) : Color.clear)
            .contextMenu {
              if row.opensDiff, row.kind != "Deleted" && row.kind != "Unavailable" {
                NavigationLink("View source") {
                  SourceView(location: .computer(snapshot.active, row.path))
                }
              }
              ShareLink("Share file path", item: row.path)
            }
            .accessibilityLabel(row.path)
            .accessibilityValue(
              [row.kind ?? "Unchanged", priorities[row.path].map { "\($0) priority" }].compactMap {
                $0
              }.joined(separator: ", "))
          }
        }
        .listRowSeparator(.hidden)
        .listRowInsets(EdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 16))
      } header: {
        HStack {
          Label(snapshot.current?.branch ?? "", systemImage: "arrow.triangle.branch")
          Spacer()
          if let review = snapshot.review { Text("\(review.files.count) changed") }
        }.font(.caption.monospaced()).textCase(nil)
      }
    }
    .listStyle(.plain)
    .overlay {
      if tree == nil || snapshot.loading {
        ProgressView("Reading files…")
      } else if rows.isEmpty && searching {
        ContentUnavailableView.search(text: query)
      } else if rows.isEmpty {
        ContentUnavailableView(
          "No files", systemImage: "folder",
          description: Text(snapshot.warning ?? "This project has no visible files."))
      }
    }
    .navigationTitle(snapshot.current?.name ?? "Files")
    .toolbar {
      Button {
        updateFolders([])
      } label: {
        Image(systemName: "arrow.up.left.and.arrow.down.right")
      }
      .disabled(opened.isEmpty || searching)
      .accessibilityLabel("Collapse all folders")
    }
    .searchable(text: $query, prompt: "Find a file or folder")
    .task(id: snapshot.revision) {
      guard let review = snapshot.review, loadedRevision != snapshot.revision else { return }
      let built = await Task.detached(priority: .userInitiated) {
        FolderTree(
          unchanged: review.unchanged,
          changes: Dictionary(
            review.files.map { ($0.path, $0.kind) }, uniquingKeysWith: { _, new in new }))
      }.value
      guard !Task.isCancelled else { return }
      if tree == nil { opened = (try? JSONDecoder().decode(Set<String>.self, from: stored)) ?? [] }
      priorities = Dictionary(
        review.files.map { ($0.path, $0.priority) }, uniquingKeysWith: { _, new in new })
      tree = built
      loadedRevision = snapshot.revision
      rows = built.visible(opened: opened, query: query)
    }
    .task(id: query) {
      guard let tree else { return }
      if !searching {
        rows = tree.visible(opened: opened)
        return
      }
      let filter = query
      let revision = loadedRevision
      try? await Task.sleep(for: .milliseconds(150))
      guard !Task.isCancelled else { return }
      let matches = await Task.detached { tree.visible(opened: [], query: filter) }.value
      if !Task.isCancelled && loadedRevision == revision { rows = matches }
    }
  }
}

private struct FolderLine: View {
  let row: FolderTree.Row
  let expanded: Bool
  var body: some View {
    HStack(spacing: 8) {
      Image(systemName: expanded ? "chevron.down" : "chevron.right")
        .font(.caption.weight(.semibold)).foregroundStyle(.secondary).frame(width: 14)
      Image(systemName: expanded ? "folder.fill" : "folder")
        .foregroundStyle(.secondary).frame(width: 20)
      Text(verbatim: row.label).lineLimit(1).truncationMode(.middle)
      Spacer()
      if row.changed > 0 { Circle().fill(.orange).frame(width: 7, height: 7) }
    }
    .padding(.leading, CGFloat(min(row.depth, 10)) * 14)
    .frame(minHeight: 42).contentShape(Rectangle())
  }
}

private struct FileLine: View {
  let row: FolderTree.Row
  let priority: String?
  private var tint: Color {
    switch row.marker {
    case "A": .green
    case "D", "!": .red
    case "M": .orange
    case "R": .blue
    default: .primary
    }
  }
  private var icon: (String, Color) {
    let name = row.label.lowercased()
    if name == ".env" || name.hasPrefix(".env.") || name.hasSuffix(".env") {
      return ("key", .orange)
    }
    if name.hasPrefix(".git") { return ("arrow.triangle.branch", .orange) }
    if name.hasSuffix(".lock") || name == "package-lock.json" { return ("lock.doc", .secondary) }
    switch (name as NSString).pathExtension {
    case "md", "mdx", "markdown", "mdown", "mkd", "rst", "adoc": return ("doc.richtext", .blue)
    case "png", "jpg", "jpeg", "svg", "gif", "webp", "ico", "bmp", "tif", "tiff":
      return ("photo", .purple)
    case "js", "mjs", "cjs": return ("chevron.left.forwardslash.chevron.right", .yellow)
    case "ts", "mts", "cts", "py": return ("chevron.left.forwardslash.chevron.right", .blue)
    case "tsx", "jsx": return ("atom", .cyan)
    case "swift", "rs", "html", "htm": return ("chevron.left.forwardslash.chevron.right", .orange)
    case "css", "scss", "sass", "less": return ("paintbrush", .purple)
    case "json", "jsonc": return ("curlybraces", .yellow)
    case "ps1", "sh", "bash", "zsh", "cmd", "bat": return ("terminal", .green)
    case "sql": return ("cylinder", .orange)
    case "toml", "yaml", "yml", "ini", "cfg", "conf", "xml": return ("gearshape", .secondary)
    default: return ("doc", .secondary)
    }
  }
  var body: some View {
    let style = icon
    HStack(spacing: 8) {
      Image(systemName: style.0).foregroundStyle(style.1).frame(width: 20)
      Text(verbatim: row.label).lineLimit(1).truncationMode(.middle).foregroundStyle(tint)
      Spacer()
      if let priority { PriorityBadge(level: priority) }
      Text(row.marker).font(.caption.monospaced().bold()).foregroundStyle(tint)
    }.padding(.leading, 22 + CGFloat(min(row.depth, 10)) * 14).frame(minHeight: 42)
  }
}
