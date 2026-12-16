import Foundation

/// In-memory replacement for the device-only Keychain in the macOS CLI test.
private final class MemoryStore: PairingStore {
  var item: Pairing?
  func load() -> Pairing? { item }
  func save(_ credential: Pairing) { item = credential }
  func clear() { item = nil }
}

@main
enum LinkSmoke {
  @MainActor static func waitFor(_ condition: () -> Bool) async throws {
    for _ in 0..<300 {
      if condition() { return }
      try await Task.sleep(for: .milliseconds(50))
    }
    throw LinkError("Timed out waiting for session")
  }

  @MainActor static func reject(_ pair: Pairing, resume: Bool = false) async {
    let link = PhoneLink(pair)
    defer { link.close() }
    do {
      try await link.connect(pair, resuming: resume)
      fatalError("Invalid credential accepted")
    } catch {}
  }

  @MainActor static func main() async throws {
    guard let code = readLine() else { throw LinkError("Missing test code") }
    let pair = try Pairing(code, loopback: true)
    precondition((try? Pairing(code)) == nil)
    for part in [3, 4] {
      var fields = code.split(separator: " ").map(String.init)
      fields[part] = String(repeating: "A", count: 43)
      await reject(try Pairing(fields.joined(separator: " "), loopback: true))
    }
    let store = MemoryStore()
    let phone = Session(store: store)
    phone.setActive(true)
    try await phone.pair(pair)
    try await waitFor { phone.state?.revision == 1 }
    precondition(phone.state?.current?.name == "Test" && phone.state?.review?.files.count == 0)
    guard let credential = store.item, credential.token != pair.token else {
      fatalError("No separate resume key")
    }
    let diff = try await phone.read(
      Command(op: "diff", project: 1, path: "test.rs", since: true), as: Diff.self)
    precondition(diff.lines.first?.text == "✓")
    phone.draft = "unfinished"
    phone.setActive(false)
    precondition(phone.state?.revision == 1)
    await reject(pair)
    await reject(pair, resume: true)
    // Two foreground transitions and one recreation, all without the original code.
    for expected in 2...3 {
      phone.setActive(true)
      try await waitFor { phone.state?.revision == UInt64(expected) && !phone.reconnecting }
      precondition(phone.draft == "unfinished")
      phone.setActive(false)
    }
    let restored = Session(store: store)
    restored.setActive(true)
    try await waitFor { restored.state?.revision == 4 && !restored.reconnecting }
    // The host breaks this socket. A fresh snapshot must arrive automatically.
    try await waitFor { restored.state?.revision == 5 && !restored.reconnecting }
    restored.disconnect()
    precondition(store.item == nil && restored.state == nil)
    try await Task.sleep(for: .milliseconds(300))
  }
}
