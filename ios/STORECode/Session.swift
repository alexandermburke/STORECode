import SwiftUI

@MainActor
final class Session: ObservableObject {
  @Published private(set) var state: Snapshot?
  @Published private(set) var connecting = false
  @Published var problem: String?
  @Published var draft: String?
  private var link: PhoneLink?
  private var poll: Task<Void, Never>?
  private var fetching = false

  func pair(_ code: String) async {
    guard !connecting else { return }
    connecting = true
    defer { connecting = false }
    do {
      let pair = try Pairing(code)
      let connection = PhoneLink(pair)
      link = connection
      try await connection.connect(pair)
      try await refresh()
      poll = Task { [weak self] in
        while !Task.isCancelled {
          do {
            try await Task.sleep(for: .seconds(1.5))
            try await self?.refresh()
          } catch {
            guard !Task.isCancelled else { return }
            self?.disconnect()
            self?.problem = error.localizedDescription
            return
          }
        }
      }
    } catch {
      disconnect()
      problem = error.localizedDescription
    }
  }

  func disconnect() {
    poll?.cancel()
    link?.close()
    link = nil
    state = nil
  }

  func refresh() async throws {
    guard !fetching, let link else { return }
    fetching = true
    defer { fetching = false }
    let previous = state
    let query = Command(op: "snapshot", project: previous?.active, known: previous?.revision)
    guard var next = try await link.request(query, as: Snapshot.self), self.link === link else {
      return
    }
    if next.active == previous?.active && next.revision == previous?.revision && next.review == nil
    {
      next.review = previous?.review
    }
    state = next
  }

  func read<T: Decodable>(_ command: Command, as: T.Type) async throws -> T {
    guard let link, let value = try await link.request(command, as: T.self), self.link === link
    else {
      throw LinkError("Reconnect to the Mac.")
    }
    return value
  }

  @discardableResult
  func send(_ command: Command) async -> Bool {
    do {
      guard let link else { return false }
      _ = try await link.request(command, as: Empty.self)
      try await refresh()
      return true
    } catch {
      problem = error.localizedDescription
      return false
    }
  }
}
