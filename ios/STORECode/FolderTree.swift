import Foundation

/// Build once per review revision. The desktop sends repository-relative paths
/// with forward slashes on both platforms. Follow crates/core/src/tree.rs.
struct FolderTree: Sendable {
  struct Row: Identifiable, Sendable {
    let path: String
    let label: String
    let depth: Int
    let changed: Int
    let kind: String?
    let folder: Bool
    var end: Int
    var id: String { (folder ? "folder:" : "file:") + path }

    var marker: String {
      switch kind {
      case "Added": "A"
      case "Modified": "M"
      case "Deleted": "D"
      case "Back to base": "R"
      case "Unavailable": "!"
      default: ""
      }
    }

    var opensDiff: Bool {
      guard let kind else { return false }
      switch (path as NSString).pathExtension.lowercased() {
      case "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "ico":
        return false
      case "md", "markdown", "mdown", "mkd", "rst", "adoc":
        return kind == "Deleted" || kind == "Unavailable"
      default: return true
      }
    }
  }

  private final class Node {
    var folders = [String: Node]()
    var files = [String: String]()
    var changed = 0

    func add(_ path: String, kind: String) {
      let parts = path.split(separator: "/")
      guard let file = parts.last else { return }
      var node = self
      for part in parts.dropLast() {
        let name = String(part)
        if let existing = node.folders[name] {
          node = existing
        } else {
          let child = Node()
          node.folders[name] = child
          node = child
        }
        if !kind.isEmpty { node.changed += 1 }
      }
      node.files[String(file)] = kind
    }

    func emit(into rows: inout [Row], prefix: String = "", depth: Int = 0) {
      func sorted<T>(_ names: Dictionary<String, T>.Keys) -> [String] {
        names.map { ($0.lowercased(), $0) }.sorted { $0 < $1 }.map { $0.1 }
      }
      for key in sorted(folders.keys) {
        guard var node = folders[key] else { continue }
        var label = key
        while node.files.isEmpty && node.folders.count == 1, let next = node.folders.first {
          label += "/" + next.key
          node = next.value
        }
        let path = prefix + label
        let index = rows.count
        rows.append(
          Row(
            path: path, label: label, depth: depth, changed: node.changed, kind: nil, folder: true,
            end: index + 1))
        node.emit(into: &rows, prefix: path + "/", depth: depth + 1)
        rows[index].end = rows.count
      }
      for name in sorted(files.keys) {
        let kind = files[name] ?? ""
        rows.append(
          Row(
            path: prefix + name, label: name, depth: depth, changed: 0,
            kind: kind.isEmpty ? nil : kind, folder: false, end: rows.count + 1))
      }
    }
  }

  private var entries = [Row]()
  init(unchanged: [String], changes: [String: String]) {
    let root = Node()
    for file in unchanged where changes[file] == nil { root.add(file, kind: "") }
    for (file, kind) in changes { root.add(file, kind: kind) }
    root.emit(into: &entries)
  }

  func visible(opened: Set<String>, query: String = "") -> [Row] {
    let search = query.trimmingCharacters(in: .whitespacesAndNewlines)
    var rows = [Row]()
    if !search.isEmpty {
      // Include the ancestry of each hit without changing the expansion state.
      var lastHit = entries.count
      for i in entries.indices.reversed() {
        let row = entries[i]
        if row.folder {
          if lastHit < row.end { rows.append(row) }
        } else if row.path.localizedCaseInsensitiveContains(search) {
          rows.append(row)
          lastHit = i
        }
      }
      return rows.reversed()
    }
    var i = 0
    while i < entries.count {
      let row = entries[i]
      rows.append(row)
      i = row.folder && !opened.contains(row.path) ? row.end : i + 1
    }
    return rows
  }
}
