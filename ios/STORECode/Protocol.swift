import Foundation

struct LinkError: LocalizedError {
  let errorDescription: String?
  init(_ description: String) { errorDescription = description }
}

struct Pairing {
  let host: String
  let port: UInt16
  let pin: String
  let token: String

  init(resuming pair: Pairing, token: String) {
    host = pair.host
    port = pair.port
    pin = pair.pin
    self.token = token
  }

  init(_ code: String, loopback: Bool = false) throws {
    let parts = code.split(whereSeparator: { $0.isWhitespace }).map(String.init)
    let invalid = LinkError(
      "Copy a new pairing code from the iPhone menu in STORE Code on your Mac.")
    guard parts.count == 5, parts[0] == "store1", let port = UInt16(parts[2]), port > 0,
      parts[3].count == 43, parts[4].count == 43
    else { throw invalid }
    let octets = parts[1].split(separator: ".").compactMap { UInt8($0) }
    guard octets.count == 4, octets.map(String.init).joined(separator: ".") == parts[1],
      octets[0] == 10 || (octets[0] == 172 && (16...31).contains(octets[1]))
        || (octets[0] == 192 && octets[1] == 168) || (loopback && parts[1] == "127.0.0.1")
    else { throw invalid }
    host = parts[1]
    self.port = port
    pin = parts[3]
    token = parts[4]
  }
}

struct Command: Encodable {
  let op: String
  var project: UInt64?
  var known: UInt64?
  var path: String?
  var since: Bool?
  var revision: UInt64?
  var expected: String?
  var name: String?
  var text: String?
  var key: String?
  var body: String?
  var programs: [String]?
  var goal: String?
}

struct Reply<T: Decodable>: Decodable {
  let ok: Bool
  let data: T?
  let error: String?
}

struct Empty: Decodable {}
struct Snapshot: Decodable {
  let active, revision: UInt64
  let projects: [Project]
  let base: String
  let loading: Bool
  let warning: String?
  let dock: Dock
  var review: Review?
  var current: Project? { projects.first { $0.id == active } }
}
struct Project: Decodable, Identifiable {
  let id: UInt64
  let name, branch: String
  let pending: Int
}
struct Review: Decodable {
  let files: [Change]
  let focus: [Focus]
  let unchanged: [String]
}
struct Change: Decodable, Identifiable {
  let path, status, priority, kind: String
  let added, removed: Int
  let markable, queued: Bool
  var id: String { path }
}
struct Focus: Decodable, Identifiable {
  let path, label, question: String
  let block: Int
  var id: String { "\(path):\(block)" }
}
struct Diff: Decodable {
  let revision: UInt64
  let note: String?
  let lines: [Line]
  let blocks: [Block]
  struct Line: Decodable {
    let text, kind: String
    let old, new: Int?
  }
  struct Block: Decodable {
    let first, last: Int?
    let question: String
    let notes: [String]
  }
}
struct Source: Decodable {
  let text, version: String?
  let editable: Bool
  let image, before: Data?
}
struct Saved: Decodable { let version: String }
struct Dock: Decodable {
  let tabs: [Terminal]
  let goal, error: String?
  let starting: Bool
  let messages: [Message]
  let statuses: [String: Status]
  var agents: [Terminal] { tabs.filter { $0.program != "shell" && !$0.exited } }
}
struct Terminal: Decodable, Identifiable {
  let name, program, title, screen: String
  let exited: Bool
  var id: String { name }
}
struct Message: Decodable, Identifiable {
  let id: UInt64
  let from, to, body: String
}
struct Status: Decodable {
  let state, activity: String
  let question: String?
  let plan: [Step]?
  let checks: [Check]?
  let files: [String]?
  struct Step: Decodable { let text, state: String }
  struct Check: Decodable {
    let name, outcome: String
    let detail: String?
  }
}
