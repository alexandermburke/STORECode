import Security
import SwiftUI

protocol PairingStore {
  func load() throws -> Pairing?
  func save(_ credential: Pairing) throws
  func clear() throws
}

/// A paired phone can control terminals. Keep its resume key local to this
/// device, readable only while unlocked, and never persist the clipboard code.
struct KeychainPairing: PairingStore {
  private var query: [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: "com.storemanagement.storecode.phone",
      kSecAttrAccount as String: "paired-mac-v1",
    ]
  }

  func load() throws -> Pairing? {
    var request = query
    request[kSecReturnData as String] = true
    var result: CFTypeRef?
    let status = SecItemCopyMatching(request as CFDictionary, &result)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = result as? Data else {
      throw LinkError("Unlock your phone to access the saved Mac pairing.")
    }
    return try Pairing(String(decoding: data, as: UTF8.self))
  }

  func save(_ credential: Pairing) throws {
    let value = "store1 \(credential.host) \(credential.port) \(credential.pin) \(credential.token)"
    let fields: [String: Any] = [
      kSecValueData as String: Data(value.utf8),
      kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
    ]
    var status = SecItemUpdate(query as CFDictionary, fields as CFDictionary)
    if status == errSecItemNotFound {
      status = SecItemAdd(query.merging(fields) { _, new in new } as CFDictionary, nil)
    }
    guard status == errSecSuccess else {
      throw LinkError("Couldn't save the Mac pairing in Keychain.")
    }
  }

  func clear() throws {
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw LinkError("Couldn't forget the Mac. Choose Stop iPhone Control on the Mac.")
    }
  }
}

@MainActor
final class Session: ObservableObject {
  @Published private(set) var state: Snapshot?
  @Published private(set) var connecting = false
  @Published private(set) var reconnecting = false
  @Published var problem: String?
  @Published var draft: String?
  private let store: PairingStore
  private var credential: Pairing?
  private var link: PhoneLink?
  private var poll: Task<Void, Never>?
  private var active = false
  private var generation = 0

  init(store: PairingStore = KeychainPairing()) { self.store = store }

  func setActive(_ value: Bool) {
    guard active != value else { return }
    active = value
    if !active {
      // Background suspension is normal. Keep the entire workspace and its
      // navigation stack, but abandon any socket with uncertain delivery.
      stopTransport()
      return
    }
    if credential == nil {
      do { credential = try store.load() } catch { problem = error.localizedDescription }
    }
    if credential != nil { supervise() }
  }

  func pair(_ code: String) async {
    do { try await pair(Pairing(code)) } catch { problem = error.localizedDescription }
  }

  func pair(_ pair: Pairing) async throws {
    guard active, !connecting, credential == nil else { return }
    connecting = true
    let connection = PhoneLink(pair)
    link = connection
    defer { if link === connection { connecting = false } }
    do {
      guard let key = try await connection.connect(pair), link === connection else { return }
      credential = key
      do { try store.save(key) } catch { problem = error.localizedDescription }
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

  func disconnect() {
    let current = link
    link = nil
    stopTransport()
    credential = nil
    state = nil
    do { try store.clear() } catch { problem = error.localizedDescription }
    guard let current else { return }
    Task {
      defer { current.close() }
      _ = try? await current.request(Command(op: "unpair"), as: Empty.self)
    }
  }

  private func supervise() {
    guard let credential else { return }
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
          reconnecting = true
          try? await Task.sleep(for: .seconds(delay))
          delay = min(12, delay * 2)
        }
      }
    }
  }

  private func refresh() async throws {
    guard let link else { throw CancellationError() }
    let previous = state
    let query = Command(op: "snapshot", project: previous?.active, known: previous?.revision)
    guard var next = try await link.request(query, as: Snapshot.self), self.link === link else {
      throw CancellationError()
    }
    if next.active == previous?.active && next.revision == previous?.revision && next.review == nil
    {
      next.review = previous?.review
    }
    state = next
  }

  func read<T: Decodable>(_ command: Command, as: T.Type) async throws -> T {
    guard !reconnecting, let link, let value = try await link.request(command, as: T.self),
      self.link === link
    else {
      throw LinkError("Wait for the Mac to reconnect.")
    }
    return value
  }

  // Never replay mutations or terminal input after a connection loss.
  @discardableResult
  func send(_ command: Command) async -> Bool {
    guard !reconnecting, let link else { return false }
    do {
      _ = try await link.request(command, as: Empty.self)
      guard self.link === link else { return false }
      try? await refresh()
      return true
    } catch {
      if active && self.link === link { problem = error.localizedDescription }
      return false
    }
  }
}
