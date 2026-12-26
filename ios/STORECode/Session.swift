import Security
import SwiftUI

struct Computers: Codable {
  var saved: [Pairing] = []
  var selected: String?

  var current: Pairing? { saved.first { $0.id == selected } }

  static func decode(_ data: Data) throws -> Computers {
    // Build 2 saved one device in this Keychain slot.
    if data.starts(with: "store1 ".utf8) {
      let legacy = try Pairing(String(decoding: data, as: UTF8.self))
      return Computers(saved: [legacy], selected: legacy.id)
    }
    let list = try JSONDecoder().decode(Computers.self, from: data)
    guard Set(list.saved.map(\.id)).count == list.saved.count,
      list.selected == nil || list.current != nil
    else { throw LinkError("Invalid saved computer list.") }
    return list
  }

  mutating func add(_ computer: Pairing) {
    saved.removeAll { $0.id == computer.id }
    saved.insert(computer, at: 0)
    selected = computer.id
  }
}

protocol PairingStore {
  func load() throws -> Computers?
  func save(_ computers: Computers) throws
  func clear() throws
}

/// Keep the terminal access key on this device and require an unlock.
/// Never save the clipboard code.
struct KeychainPairing: PairingStore {
  private var query: [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: "com.storemanagement.storecode.phone",
      kSecAttrAccount as String: "paired-mac-v1",
    ]
  }

  func load() throws -> Computers? {
    var request = query
    request[kSecReturnData as String] = true
    var result: CFTypeRef?
    let status = SecItemCopyMatching(request as CFDictionary, &result)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = result as? Data else {
      throw LinkError("Unlock your phone to access the saved computers.")
    }
    return try Computers.decode(data)
  }

  func save(_ computers: Computers) throws {
    let value = try JSONEncoder().encode(computers)
    let fields: [String: Any] = [
      kSecValueData as String: value,
      kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
    ]
    var status = SecItemUpdate(query as CFDictionary, fields as CFDictionary)
    if status == errSecItemNotFound {
      status = SecItemAdd(query.merging(fields) { _, new in new } as CFDictionary, nil)
    }
    guard status == errSecSuccess else {
      throw LinkError("Couldn't save computers in Keychain.")
    }
  }

  func clear() throws {
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw LinkError("Couldn't forget the computer. Choose Stop and Forget iPhone on the desktop.")
    }
  }
}

@MainActor
final class Session: ObservableObject {
  @Published private(set) var state: Snapshot?
  @Published private(set) var marking = false
  @Published private(set) var connecting = false
  @Published private(set) var reconnecting = false
  /// Set when the selected computer rejected this phone. Reconnecting stops until it's paired again.
  @Published private(set) var lost: String?
  @Published var problem: String?
  @Published var draft: String?
  private let store: PairingStore
  @Published private(set) var computers = Computers()
  private var loaded = false
  var current: Pairing? { computers.current }
  private var credential: Pairing? { current }
  private var link: PhoneLink?
  private var poll: Task<Void, Never>?
  private var active = false
  private var generation = 0
  private var refreshSequence = 0
  private var requireReview = false

  init(store: PairingStore = KeychainPairing()) { self.store = store }

  func setActive(_ value: Bool) {
    guard active != value else { return }
    active = value
    if !active {
      // Keep the workspace and navigation on suspend. Drop the socket if delivery is uncertain.
      stopTransport()
      return
    }
    if !loaded {
      do {
        computers = try store.load() ?? Computers()
        loaded = true
      } catch {
        problem = error.localizedDescription
        return
      }
    }
    if credential != nil { supervise() }
  }

  func pair(_ code: String) async {
    do { try await pair(Pairing(code)) } catch { problem = error.localizedDescription }
  }

  func pair(_ pair: Pairing) async throws {
    guard active, loaded, !connecting, credential == nil else { return }
    connecting = true
    let connection = PhoneLink(pair)
    link = connection
    defer { if link === connection { connecting = false } }
    do {
      guard let key = try await connection.connect(pair), link === connection else { return }
      var updated = computers
      updated.add(key)
      do { try persist(updated) } catch {
        _ = try? await connection.request(Command(op: "unpair"), as: Empty.self)
        throw error
      }
      lost = nil
      supervise()
    } catch {
      guard link === connection else { return }
      stopTransport()
      throw error
    }
  }

  private func stopTransport() {
    generation += 1
    poll?.cancel()
    poll = nil
    link?.close()
    link = nil
    connecting = false
    reconnecting = false
  }

  private func persist(_ updated: Computers) throws {
    if updated.saved.isEmpty { try store.clear() } else { try store.save(updated) }
    computers = updated
  }

  /// Disconnect only the socket. Keep pairing, terminals and review state on the desktop.
  func select(_ id: String?) {
    guard !connecting, id != computers.selected,
      id == nil || computers.saved.contains(where: { $0.id == id })
    else { return }
    var updated = computers
    updated.selected = id
    do { try persist(updated) } catch {
      problem = error.localizedDescription
      return
    }
    stopTransport()
    state = nil
    lost = nil
    if active && id != nil { supervise() }
  }

  func rename(_ id: String, to name: String) {
    let label = name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !label.isEmpty, let index = computers.saved.firstIndex(where: { $0.id == id }) else {
      return
    }
    var updated = computers
    updated.saved[index].name = String(label.prefix(64))
    do { try persist(updated) } catch { problem = error.localizedDescription }
  }

  func forget(_ id: String) {
    let wasSelected = id == computers.selected
    var updated = computers
    updated.saved.removeAll { $0.id == id }
    if wasSelected {
      updated.selected = nil
      lost = nil
    }
    do { try persist(updated) } catch {
      problem = error.localizedDescription
      return
    }
    guard wasSelected else { return }
    let currentLink = link
    link = nil
    stopTransport()
    state = nil
    guard let currentLink else { return }
    Task {
      defer { currentLink.close() }
      _ = try? await currentLink.request(Command(op: "unpair"), as: Empty.self)
    }
  }

  private func supervise() {
    guard let credential, lost == nil else { return }
    let run = generation
    reconnecting = link == nil
    poll = Task {
      var delay = 1
      while active && generation == run && !Task.isCancelled {
        do {
          if link == nil {
            let candidate = PhoneLink(credential)
            link = candidate
            try await candidate.connect(credential, resuming: true)
          }
          try await refresh()
          guard generation == run else { return }
          reconnecting = false
          delay = 1
          try await Task.sleep(for: .seconds(1.5))
        } catch {
          guard generation == run, !Task.isCancelled else { return }
          link?.close()
          link = nil
          if let failure = error as? LinkError, failure.needsPairing {
            reconnecting = false
            lost = failure.errorDescription
            return
          }
          reconnecting = true
          try? await Task.sleep(for: .seconds(delay))
          delay = min(12, delay * 2)
        }
      }
    }
  }

  private func refresh() async throws {
    guard let link else { throw CancellationError() }
    refreshSequence &+= 1
    let sequence = refreshSequence
    let query = Command(
      op: "snapshot", project: state?.active, known: requireReview ? nil : state?.revision)
    guard var next = try await link.request(query, as: Snapshot.self), self.link === link else {
      throw CancellationError()
    }
    // A queued poll can predate the last action.
    guard sequence == refreshSequence else { return }
    if next.active == state?.active && next.revision == state?.revision && next.review == nil {
      next.review = state?.review
    } else {
      requireReview = false
    }
    state = next
  }

  func read<T: Decodable>(_ command: Command, as: T.Type) async throws -> T {
    guard !reconnecting, command.project == state?.active, let link,
      let value = try await link.request(command, as: T.self),
      self.link === link
    else {
      throw LinkError("Wait for the computer to reconnect.")
    }
    return value
  }

  // Never replay edits or terminal input after reconnecting.
  @discardableResult
  func send(_ command: Command) async -> Bool {
    guard !reconnecting, let link, let project = command.project,
      command.op == "select"
        ? state?.projects.contains(where: { $0.id == project }) == true : state?.active == project
    else { return false }
    if command.op == "teamMessage" {
      guard let team = state?.dock.team, let chat = team.chat, chat.id == command.control,
        team.acceptsMessages, let audience = command.audience, chat.canSend(to: audience)
      else {
        problem = "The team changed. Check the recipients and try again."
        return false
      }
    }
    let isMark = command.op == "mark" || command.op == "markAll"
    if isMark {
      guard !marking, command.revision == state?.revision else { return false }
      marking = true
    }
    defer { if isMark { marking = false } }
    do {
      _ = try await link.request(command, as: Empty.self)
      guard self.link === link else { return false }
      if isMark {
        refreshSequence &+= 1
        if var confirmed = state, confirmed.active == project,
          confirmed.revision == command.revision
        {
          confirmed.review?.acknowledge(command)
          state = confirmed
        }
        // Refresh counts and decisions on the next poll. Retry reads only, never toggles.
        requireReview = true
        do { try await refresh() } catch {
          if active && self.link === link {
            problem = "The computer accepted the review. Refreshing the queue…"
          }
        }
      } else {
        try? await refresh()
      }
      return true
    } catch {
      if active && self.link === link { problem = error.localizedDescription }
      return false
    }
  }
}
