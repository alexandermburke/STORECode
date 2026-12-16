import Foundation

/// Run by the Rust host test with a disposable loopback-only pairing code.
@main
enum LinkSmoke {
  @MainActor static func main() async throws {
    guard let code = readLine() else { throw LinkError("Missing test code") }
    let pair = try Pairing(code, loopback: true)
    precondition((try? Pairing(code)) == nil)
    for part in [3, 4] {
      var fields = code.split(separator: " ").map(String.init)
      fields[part] = String(repeating: "A", count: 43)
      let bad = try Pairing(fields.joined(separator: " "), loopback: true)
      let unauthorized = PhoneLink(bad)
      do {
        try await unauthorized.connect(bad)
        fatalError("Invalid pairing accepted")
      } catch {
        unauthorized.close()
      }
    }
    let link = PhoneLink(pair)
    try await link.connect(pair)
    let state = try await link.request(Command(op: "snapshot"), as: Snapshot.self)
    precondition(state?.current?.name == "Test" && state?.review?.files.count == 0)
    let diff = try await link.request(
      Command(op: "diff", project: 1, path: "test.rs", since: true), as: Diff.self)
    precondition(diff?.lines.first?.text == "✓")
    link.close()
  }
}
