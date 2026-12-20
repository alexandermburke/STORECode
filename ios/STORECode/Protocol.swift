import Foundation

struct LinkError: LocalizedError {
  let errorDescription: String?
  init(_ description: String) { errorDescription = description }
}

struct Pairing: Codable {
  let host: String
  let port: UInt16
  let pin: String
  let token: String
  let platform: String
  var name: String

  var id: String { pin }

  private enum CodingKeys: String, CodingKey { case host, port, pin, token, platform, name }

  init(from decoder: Decoder) throws {
    let fields = try decoder.container(keyedBy: CodingKeys.self)
    let endpoint = try fields.decode(String.self, forKey: .host)
    let port = try fields.decode(UInt16.self, forKey: .port)
    let pin = try fields.decode(String.self, forKey: .pin)
    let token = try fields.decode(String.self, forKey: .token)
    let raw = try Pairing("store1 \(endpoint) \(port) \(pin) \(token)")
    self.init(
      resuming: raw, token: token, computer: try fields.decode(String.self, forKey: .name),
      platform: try fields.decode(String.self, forKey: .platform))
  }

  init(resuming pair: Pairing, token: String, computer: String? = nil, platform: String? = nil) {
    host = pair.host
    port = pair.port
    pin = pair.pin
    self.token = token
    self.platform = platform == "Windows" ? "Windows" : "macOS"
    let label = (computer ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    name = label.isEmpty ? "\(self.platform) · \(pair.host)" : String(label.prefix(64))
  }

  init(_ code: String, loopback: Bool = false) throws {
    let invalid = LinkError(
      "Use the pairing QR code from STORE Code settings on your computer.")
    guard code.utf8.count <= 256 else { throw invalid }
    let parts = code.split(whereSeparator: { $0.isWhitespace }).map(String.init)
    func valid(_ value: String) -> Bool {
      value.utf8.count == 43
        && value.utf8.allSatisfy {
          (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0) || $0 == 45
            || $0 == 95
        }
    }
    guard parts.count == 5, parts[0] == "store1", let port = UInt16(parts[2]), port > 0,
      valid(parts[3]), valid(parts[4])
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
    platform = "macOS"  // Older codes were macOS only.
    name = "Mac · \(host)"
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
  var control: UInt64?
  var intent: TeamIntent?
  var audience: TeamAudience?
  var images: [Data]?
  var provider: String?
  var field: String?
  var value: String?
  var id: UInt64?
  var index: Int?
  var offset: UInt64?
}

/// Supplied by the paired desktop so each host can offer different CLI versions.
struct AgentOption: Decodable, Identifiable {
  struct Choice: Decodable, Identifiable {
    let id, label: String
  }
  let provider, field, selected: String
  let choices: [Choice]
  var id: String { provider + "." + field }
  var label: String { choices.first { $0.id == selected }?.label ?? selected }
  var available: Bool { choices.count > 1 || !selected.isEmpty }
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
  let usage: [ProviderUsage]?
  let agentOptions: [AgentOption]?
  var review: Review?
  var current: Project? { projects.first { $0.id == active } }
}
/// Older desktops omit provider limits.
struct ProviderUsage: Decodable, Identifiable {
  struct Window: Decodable, Identifiable {
    let label: String
    let used: Double
    let resets: String?
    var id: String { label }
  }
  let name: String
  let windows: [Window]
  let note: String?
  var id: String { name }
}
struct Project: Decodable, Identifiable {
  let id: UInt64
  let name, branch: String
  let pending: Int
}
struct Review: Decodable {
  private(set) var files: [Change]
  private(set) var focus: [Focus]
  let unchanged: [String]

  var pending: [Change] { files.filter { $0.queued && $0.status != "Reviewed" } }
  var pendingFocus: [Focus] {
    let paths = Set(pending.map(\.path))
    return focus.filter { paths.contains($0.path) }
  }

  // Mark the whole file once. Get fresh steps from the host after edits or reopening.
  mutating func acknowledge(_ command: Command) {
    guard command.op == "mark" || command.op == "markAll" else { return }
    var marked = Set<String>()
    for index in files.indices where files[index].markable {
      if command.op == "mark" {
        guard files[index].path == command.path else { continue }
      } else if !files[index].queued {
        continue
      }
      let reopen = command.op == "mark" && files[index].status == "Reviewed"
      files[index].status = reopen ? "Pending" : "Reviewed"
      files[index].queued = reopen
      if !reopen { marked.insert(files[index].path) }
    }
    focus.removeAll { marked.contains($0.path) }
  }
}
struct Change: Decodable, Identifiable {
  let path: String
  var status: String
  let priority, kind: String
  let added, removed: Int
  let markable: Bool
  var queued: Bool
  var id: String { path }
}
struct Focus: Decodable, Identifiable {
  let path: String
  let agentNote: String?
  let priority: String?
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
    let notes: [String]
  }
}
struct Source: Decodable {
  let text, version: String?
  let editable: Bool
  let image, before: Data?
}
struct Saved: Decodable { let version: String }
enum TeamIntent: String, Encodable {
  case ask, keep, confirm, force, detach
}
enum TeamAudience: String, Encodable {
  case lead, team
}
struct TeamChat: Decodable, Identifiable {
  let id, after: UInt64
  let lead: String
  let members, live: [String]

  static let briefing =
    "Give me a quick update. What is each agent doing, what has finished, what is blocked, and what do you need from me?"

  func conversation(in messages: [Message]) -> [Message] {
    var batches = Set<UInt64>()
    return messages.filter { message in
      guard message.id > after else { return false }
      if message.from == "reviewer" && members.contains(message.to) {
        // One team send creates a separate inbox ID for every recipient.
        return message.batch.map { batches.insert($0).inserted } ?? true
      }
      return message.to == "reviewer" && members.contains(message.from)
    }
  }

  func openingGoal(_ goal: String?, in turns: [Message]) -> String? {
    guard let text = goal?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty,
      !turns.contains(where: { $0.from == "reviewer" && $0.body.contains(text) })
    else { return nil }
    return text
  }

  func canSend(to audience: TeamAudience) -> Bool {
    audience == .lead ? live.contains(lead) : !live.isEmpty
  }
}
struct TeamControls: Decodable {
  enum Phase: String, Decodable {
    case running, attached, asking, busy, waiting, overdue, ready
  }
  let id: UInt64
  let phase: Phase
  let waiting: [String]
  let chat: TeamChat?
  var acceptsMessages: Bool { phase == .running || phase == .attached }
}

struct AgentOutlook: Decodable {
  struct Progress: Decodable {
    let done, total: Int
  }
  struct Activity: Decodable {
    let name, task: String
  }
  struct FinalUpdate: Decodable {
    struct Note: Decodable {
      let name, text: String
    }
    struct Failure: Decodable {
      let name, check: String
      let detail: String?
    }
    let notes: [Note]
    let failing: [Failure]
  }
  let result: FinalUpdate?
  let headline, eta, phase: String
  let goal, updated: String?
  let progress: Progress?
  let now: [Activity]
  let more: Int
}

struct Dock: Decodable {
  let imageInput: Bool?
  let outlook: AgentOutlook?
  let team: TeamControls?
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
  let assignment: Message?
  var id: String { name }
}
struct Message: Decodable, Identifiable {
  let id: UInt64
  let from, to, body: String
  let batch, reply_to: UInt64?
  let sent_at_ms: Int64?
  /// Images the agent named. Load each one with `messageImage`.
  let images: Int?
  /// Videos the agent named. Load each one in parts with `messageVideo`.
  let videos: [SharedVideoInfo]?
  /// The body with media links shown by their labels.
  let display: String?
  var shown: String { display ?? body }
  var sentAt: Date? {
    sent_at_ms.map { Date(timeIntervalSince1970: Double($0) / 1000) }
  }
}
/// Keep setup instructions out of the direct conversation, and peer traffic in Activity.
struct AgentThread {
  let messages: [Message]
  let assignment: Message?
  let activity: [Message]

  init(name: String, dock: Dock) {
    let team = dock.team?.chat
    let after = team?.members.contains(name) == true ? team?.after ?? 0 : 0
    let turns = dock.messages.filter { message in
      message.id > after
        && ((message.from == "reviewer" && message.to == name)
          || (message.from == name && message.to == "reviewer"))
    }
    messages = turns
    let initial =
      dock.tabs.first { $0.name == name }?.assignment
      ?? dock.messages.first {
        $0.to == name
          && ($0.from == "reviewer"
            || ($0.from == team?.lead && $0.from != name))
      }
    let pinned = initial.flatMap { note in turns.contains { $0.id == note.id } ? nil : note }
    assignment = pinned
    activity = dock.messages.filter {
      ($0.to == name || $0.from == name || $0.to == "all")
        && $0.id != pinned?.id && $0.to != "reviewer" && $0.from != "reviewer"
    }
  }
}

struct SharedVideoInfo: Decodable {
  let name: String
  let ext: String?
}

struct Status: Decodable {
  let state, activity: String
  let question, summary: String?
  let plan: [Step]?
  let checks: [Check]?
  let files: [String]?
  struct Step: Decodable { let text, state: String }
  struct Check: Decodable {
    let name, outcome: String
    let detail: String?
  }
}
