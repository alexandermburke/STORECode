import Foundation

@main
enum FolderSmoke {
  static func main() {
    let tree = FolderTree(
      unchanged: [
        "src/lib/Z.ts", "src/lib/a.ts", "z.md", "CHANGELOG", "one/path/solo.txt",
        "src/lib/child/nested.rs",
      ],
      changes: [
        "src/lib/z.swift": "Modified", "src/lib/child/wip.py": "Added", "old.txt": "Deleted",
        "README.md": "Modified", "a.png": "Modified",
      ])
    let root = tree.visible(opened: [])
    precondition(
      root.map(\.label) == [
        "one/path", "src/lib", "a.png", "CHANGELOG", "old.txt", "README.md", "z.md",
      ])
    precondition(root[1].changed == 2 && root[1].folder)
    let open = tree.visible(opened: ["src/lib", "src/lib/child"])
    precondition(
      open.map(\.label).prefix(8) == [
        "one/path", "src/lib", "child", "nested.rs", "wip.py", "a.ts", "z.swift", "Z.ts",
      ])
    precondition(open[4].depth == 2 && open[4].marker == "A" && open[4].opensDiff)
    precondition(open[6].marker == "M" && open[6].opensDiff)
    precondition(!open[3].opensDiff && !root[2].opensDiff && !root[5].opensDiff)
    precondition(root[4].marker == "D" && root[4].opensDiff)
    precondition(tree.visible(opened: ["src/lib/child"]).map(\.id) == root.map(\.id))
    precondition(
      tree.visible(opened: [], query: "WIP").map(\.label) == ["src/lib", "child", "wip.py"])
    precondition(tree.visible(opened: [], query: "missing").isEmpty)
    precondition(tree.visible(opened: [], query: "solo").map(\.label) == ["one/path", "solo.txt"])
    let large = FolderTree(
      unchanged: (0..<70000).map { "src/f\($0%100)/file\($0).ts" }, changes: [:])
    precondition(large.visible(opened: []).count == 1)
    precondition(large.visible(opened: ["src"]).count == 101)
    print("Folder navigation checks passed")
  }
}
