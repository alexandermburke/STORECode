import CoreImage
import Foundation

/// Use memory for the macOS CLI test in place of the device Keychain.
private final class MemoryStore: PairingStore {
  var item: Computers?
  func load() -> Computers? { item }
  func save(_ credential: Computers) { item = credential }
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
    let old = try JSONDecoder().decode(
      Message.self, from: Data(#"{"id":1,"from":"a","to":"b","body":"hello"}"#.utf8))
    let timed = try JSONDecoder().decode(
      Message.self, from: Data(#"{"id":2,"from":"b","to":"a","body":"hi","sent_at_ms":1500}"#.utf8))
    precondition(old.sentAt == nil && timed.sentAt == Date(timeIntervalSince1970: 1.5))
    // Check Rust's QR output with Apple's scanner.
    func decodeQR() throws -> String {
      guard let input = readLine(), let bytes = Data(base64Encoded: input),
        let image = CIImage(data: bytes),
        let detector = CIDetector(
          ofType: CIDetectorTypeQRCode, context: nil,
          options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]),
        let feature = detector.features(in: image).first as? CIQRCodeFeature,
        let value = feature.messageString
      else { throw LinkError("Unreadable QR") }
      return value
    }
    let code = try decodeQR()
    let second = try Pairing(decodeQR(), loopback: true)
    let privateCode = code.replacingOccurrences(of: "127.0.0.1", with: "192.168.1.21")
    let migrated = try Computers.decode(Data(privateCode.utf8))
    precondition(migrated.current?.platform == "macOS")
    let manual = try Pairing(privateCode)
    let other = try Pairing(privateCode.replacingOccurrences(of: manual.pin, with: second.pin))
    var vault = migrated
    vault.add(
      Pairing(resuming: other, token: second.token, computer: "Test PC", platform: "Windows"))
    let restoredVault = try Computers.decode(JSONEncoder().encode(vault))
    precondition(restoredVault.saved.count == 2 && restoredVault.current?.platform == "Windows")
    precondition((try? Pairing(code.replacingOccurrences(of: "127.0.0.1", with: "8.8.8.8"))) == nil)
    precondition((try? Pairing("https://example.com/")) == nil)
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
    guard let credential = store.item?.current, credential.token != pair.token else {
      fatalError("No separate resume key")
    }
    guard let row = phone.state?.agentOptions?.first(where: { $0.id == "Claude.Model" }),
      let option = row.choices.first(where: { $0.label == "Opus" })
    else { fatalError("Missing model menu") }
    let changed = await phone.send(
      Command(
        op: "setAgentOption", project: 1, provider: row.provider, field: row.field, value: option.id
      ))
    precondition(changed)
    let diff = try await phone.read(
      Command(op: "diff", project: 1, path: "test.rs", since: true), as: Diff.self)
    precondition(diff.lines.first?.text == "✓")
    phone.draft = "unfinished"
    phone.setActive(false)
    precondition(phone.state?.revision == 1)
    await reject(pair)
    await reject(pair, resume: true)
    // Resume twice and recreate the session without the pairing code.
    for expected in 2...3 {
      phone.setActive(true)
      try await waitFor { phone.state?.revision == UInt64(expected) && !phone.reconnecting }
      precondition(phone.draft == "unfinished")
      phone.setActive(false)
    }
    let restored = Session(store: store)
    restored.setActive(true)
    try await waitFor { restored.state?.revision == 4 && !restored.reconnecting }
    // Drop the socket and expect a fresh snapshot automatically.
    try await waitFor { restored.state?.revision == 5 && !restored.reconnecting }
    precondition(restored.state?.review?.pendingFocus.count == 2)
    precondition(restored.state?.review?.pendingFocus.first?.priority == "Medium")
    precondition(restored.state?.review?.pendingFocus.last?.priority == nil)
    let marked = await restored.send(Command(op: "mark", project: 1, path: "test.rs", revision: 5))
    precondition(marked && restored.state?.review?.pendingFocus.isEmpty == true)
    precondition(restored.state?.review?.pending.isEmpty == true)
    precondition(restored.state?.review?.files.first?.status == "Reviewed")
    precondition(restored.problem != nil)
    restored.select(nil)
    precondition(restored.state == nil && store.item?.saved.count == 1)
    try await restored.pair(second)
    try await waitFor { restored.state?.revision == 6 }
    precondition(store.item?.saved.count == 2)
    let staleWrite = await restored.send(
      Command(op: "terminal", project: 1, name: "shell-1", key: "enter"))
    precondition(!staleWrite)
    restored.rename(pair.id, to: "Work laptop")
    restored.select(pair.id)
    try await waitFor { restored.state?.revision == 7 }
    precondition(restored.current?.name == "Work laptop")
    precondition(restored.state?.review?.pending.first?.status == "Changed")
    precondition(restored.state?.review?.pendingFocus.count == 2)
    let usage = restored.state?.usage
    precondition(usage?.count == 2 && usage?.first?.windows.isEmpty == true)
    precondition(usage?.last?.windows.first?.used == 21)
    precondition(usage?.last?.windows.first?.resets == "2h 0m")
    let summary = restored.state?.dock.outlook
    precondition(summary?.goal == "Test release" && summary?.progress?.done == 1)
    precondition(summary?.progress?.total == 4 && summary?.now.first?.name == "worker")
    precondition(summary?.result?.notes.first?.text == "All tests pass")
    precondition(summary?.updated == "Last update just now")
    guard let team = restored.state?.dock.team, team.phase == .running else {
      fatalError("Missing team")
    }
    guard let chat = team.chat else { fatalError("Missing chat") }
    let stale = await restored.send(
      Command(op: "teamMessage", project: 1, body: "Stale", control: 40, audience: .lead))
    precondition(!stale)
    let brief = await restored.send(
      Command(
        op: "teamMessage", project: 1, body: TeamChat.briefing, control: chat.id, audience: .lead))
    precondition(brief)
    let broadcast = await restored.send(
      Command(
        op: "teamMessage", project: 1, body: "Check totals", control: chat.id, audience: .team))
    precondition(broadcast)
    let history = chat.conversation(in: restored.state!.dock.messages)
    precondition(history.map(\.id) == [5, 6, 8] && history.last?.reply_to == 7)
    let dock = restored.state!.dock
    precondition(chat.openingGoal(dock.goal, in: history) == "Test release")
    precondition(chat.openingGoal("Check totals", in: history) == nil)
    let workerChat = AgentThread(name: "worker", dock: dock)
    precondition(workerChat.messages.map(\.id) == [7, 8])
    precondition(workerChat.assignment?.body == "Private assignment")
    precondition(workerChat.activity.isEmpty)
    let leadChat = AgentThread(name: "lead", dock: dock)
    precondition(leadChat.messages.map(\.id) == [5, 6])
    precondition(leadChat.assignment?.body == "Role prompt")
    precondition(leadChat.activity.map(\.id) == [3])
    let earlier = try JSONDecoder().decode(
      Dock.self,
      from: Data(
        #"""
        {"tabs":[{"name":"worker","title":"","screen":"","program":"codex","exited":false,
          "assignment":{"id":1,"from":"lead","to":"worker","body":"Check [pricing](/tmp/pricing.mov)",
          "display":"Check pricing","videos":[{"name":"pricing","ext":"mov"}]}}],
          "statuses":{},"starting":false,"messages":[
          {"id":90,"from":"worker","to":"reviewer","body":"Done","images":2}]}
        """#.utf8))
    let longChat = AgentThread(name: "worker", dock: earlier)
    precondition(longChat.assignment?.shown == "Check pricing")
    precondition(longChat.assignment?.videos?.first?.ext == "mov")
    precondition(longChat.messages.first?.images == 2 && longChat.messages.first?.shown == "Done")
    let videoRequest = Command(op: "messageVideo", project: 1, id: 1, index: 0, offset: 6_291_456)
    let part =
      try JSONSerialization.jsonObject(with: JSONEncoder().encode(videoRequest)) as? [String: Any]
    precondition(part?["offset"] as? Int == 6_291_456 && part?["path"] == nil)
    let asked = await restored.send(Command(op: "team", project: 1, control: team.id, intent: .ask))
    guard asked, let saving = restored.state?.dock.team, saving.phase == .ready,
      saving.id != team.id
    else {
      fatalError("Missing confirmation")
    }
    let ended = await restored.send(
      Command(op: "team", project: 1, control: saving.id, intent: .confirm))
    precondition(ended && restored.state?.dock.team == nil)
    let pixels = CIImage(color: .red).cropped(to: CGRect(x: 0, y: 0, width: 8, height: 8))
    guard
      let jpeg = CIContext().jpegRepresentation(
        of: pixels, colorSpace: CGColorSpaceCreateDeviceRGB())
    else {
      fatalError("Cannot encode test JPEG")
    }
    let pasted = await restored.send(
      Command(op: "terminal", project: 1, name: "shell-1", text: "inspect", images: [jpeg]))
    precondition(pasted && restored.state?.revision == 73)
    restored.forget(pair.id)
    precondition(store.item?.saved.count == 1 && restored.state == nil)
    restored.select(second.id)
    try await waitFor { restored.state?.revision == 8 }
    restored.forget(second.id)
    precondition(store.item == nil && restored.state == nil)
    try await Task.sleep(for: .milliseconds(300))
  }
}
