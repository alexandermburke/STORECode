import CryptoKit
import Foundation
import Network
import Security

/// Pin the original certificate on every TLS connection. Send the code once.
@MainActor
final class PhoneLink {
  private let connection: NWConnection
  private var pending: Task<Data, Error>?
  private var readiness: CheckedContinuation<Void, Error>?
  private var stopped = false
  private let queue = DispatchQueue(label: "STORECode.phone")
  private let pinCheck: PinCheck

  init(_ pair: Pairing) {
    let pin = pair.pin
    let pinCheck = PinCheck()
    self.pinCheck = pinCheck
    let tls = NWProtocolTLS.Options()
    sec_protocol_options_set_min_tls_protocol_version(tls.securityProtocolOptions, .TLSv13)
    sec_protocol_options_set_verify_block(
      tls.securityProtocolOptions,
      { _, trust, finish in
        let ref = sec_trust_copy_ref(trust).takeRetainedValue()
        guard let leaf = (SecTrustCopyCertificateChain(ref) as? [SecCertificate])?.first else {
          finish(false)
          return
        }
        let hash = SHA256.hash(data: SecCertificateCopyData(leaf) as Data)
        let actual = Data(hash).base64EncodedString().replacingOccurrences(of: "+", with: "-")
          .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        if actual != pin { pinCheck.mismatch() }
        finish(actual == pin)
      }, queue)
    let options = NWParameters(tls: tls)
    options.prohibitedInterfaceTypes = [.cellular]
    connection = NWConnection(
      host: NWEndpoint.Host(pair.host), port: NWEndpoint.Port(rawValue: pair.port)!, using: options)
  }

  private struct Hello: Encodable {
    let pair: String?
    let resume: String?
    let canResume = true
  }

  private struct Welcome: Decodable {
    let ok: Bool
    let resume: String?
    let computer: String?
    let platform: String?
  }

  /// Only pairing issues a new credential.
  @discardableResult
  func connect(_ pair: Pairing, resuming: Bool = false) async throws -> Pairing? {
    let timeout = Task {
      try await Task.sleep(for: .seconds(15))
      finishConnecting(false)
    }
    defer { timeout.cancel() }
    try await withCheckedThrowingContinuation { continuation in
      readiness = continuation
      connection.stateUpdateHandler = { [weak self] state in
        switch state {
        case .ready: Task { @MainActor in self?.finishConnecting(true) }
        case .failed, .waiting(.tls), .cancelled:
          Task { @MainActor in self?.finishConnecting(false) }
        default: break
        }
      }
      connection.start(queue: queue)
    }
    let hello = Hello(pair: resuming ? nil : pair.token, resume: resuming ? pair.token : nil)
    let data = try await exchange(JSONEncoder().encode(hello))
    let welcome = try JSONDecoder().decode(Welcome.self, from: data)
    guard welcome.ok else {
      if resuming {
        throw LinkError(
          "This computer no longer accepts this iPhone. Pair again from Settings → Pair iPhone on the computer.",
          needsPairing: true)
      }
      throw LinkError("The code expired or was already used. Pair again on your computer.")
    }
    if resuming { return nil }
    guard let token = welcome.resume, token.count == 43, token != pair.token else {
      throw LinkError("Update STORE Code on your computer to enable automatic reconnection.")
    }
    return Pairing(
      resuming: pair, token: token, computer: welcome.computer, platform: welcome.platform)
  }

  private func finishConnecting(_ ready: Bool) {
    guard let result = readiness else { return }
    readiness = nil
    connection.stateUpdateHandler = nil
    if ready {
      result.resume()
    } else {
      close()
      if pinCheck.failed {
        result.resume(
          throwing: LinkError(
            "This computer's identity changed. Pair again to trust it.", needsPairing: true))
        return
      }
      result.resume(
        throwing: LinkError(
          "Unable to verify the computer. Check Wi-Fi, local network access and your pairing code.")
      )
    }
  }

  func close() {
    guard !stopped else { return }
    stopped = true
    readiness?.resume(throwing: CancellationError())
    readiness = nil
    connection.stateUpdateHandler = nil
    pending?.cancel()
    connection.cancel()
  }

  func request<T: Decodable>(_ command: Command, as: T.Type) async throws -> T? {
    let encoder = JSONEncoder()
    encoder.outputFormatting = .withoutEscapingSlashes
    let response = try await exchange(encoder.encode(command))
    let reply = try JSONDecoder().decode(Reply<T>.self, from: response)
    guard reply.ok else { throw LinkError(reply.error ?? "Request declined by the computer.") }
    return reply.data
  }

  // Keep poll replies separate from action replies.
  private func exchange(_ payload: Data) async throws -> Data {
    guard !stopped, payload.count <= 8 * 1024 * 1024 else {
      throw LinkError("Connection closed or message too large.")
    }
    let previous = pending
    let work = Task<Data, Error> {
      _ = try await previous?.value
      try Task.checkCancellation()
      let timer = Task {
        try await Task.sleep(for: .seconds(20))
        connection.cancel()
      }
      defer { timer.cancel() }
      var size = UInt32(payload.count).bigEndian
      var packet = withUnsafeBytes(of: &size) { Data($0) }
      packet.append(payload)
      try await withCheckedThrowingContinuation {
        (continuation: CheckedContinuation<Void, Error>) in
        connection.send(
          content: packet,
          completion: .contentProcessed { error in
            if let error { continuation.resume(throwing: error) } else { continuation.resume() }
          })
      }
      let header = try await receive(4)
      let count = header.reduce(0) { ($0 << 8) | Int($1) }
      guard (1...16 * 1024 * 1024).contains(count) else {
        throw LinkError("Invalid message from the computer.")
      }
      return try await receive(count)
    }
    pending = work
    do { return try await work.value } catch {
      close()
      throw LinkError(
        "Connection interrupted. Check the computer before repeating the last action.")
    }
  }

  private func receive(_ length: Int) async throws -> Data {
    var result = Data()
    while result.count < length {
      let chunk: Data = try await withCheckedThrowingContinuation { continuation in
        connection.receive(minimumIncompleteLength: 1, maximumLength: length - result.count) {
          data, _, _, error in
          if let data, !data.isEmpty {
            continuation.resume(returning: data)
          } else {
            continuation.resume(throwing: error.map { $0 as Error } ?? LinkError("Disconnected."))
          }
        }
      }
      result.append(chunk)
    }
    return result
  }
}

/// Remember a certificate mismatch seen on the TLS queue.
private final class PinCheck: @unchecked Sendable {
  private let lock = NSLock()
  private var seen = false
  func mismatch() { lock.withLock { seen = true } }
  var failed: Bool { lock.withLock { seen } }
}
