import SwiftUI

struct TerminalsView: View {
  let snapshot: Snapshot
  @EnvironmentObject private var session: Session
  var body: some View {
    List {
      if let error = snapshot.dock.error { Text(error).foregroundStyle(.orange) }
      Section("New on \(snapshot.current?.name ?? "computer")") {
        ForEach(["Shell", "Codex", "Claude"], id: \.self) { program in
          Button {
            Task {
              await session.send(
                Command(op: "launch", project: snapshot.active, programs: [program.lowercased()]))
            }
          } label: {
            Label(program, systemImage: program == "Shell" ? "terminal" : "plus")
          }
        }
      }.disabled(snapshot.dock.starting)
      Section("Sessions") {
        if snapshot.dock.starting { ProgressView() }
        ForEach(snapshot.dock.tabs) { tab in
          NavigationLink {
            Console(project: snapshot.active, name: tab.name)
          } label: {
            VStack(alignment: .leading) {
              Text(tab.name).font(.headline)
              Text(tab.exited ? "Exited" : tab.title).font(.caption).foregroundStyle(.secondary)
            }
          }
        }
      }
    }.navigationTitle("Terminal")
  }
}

struct Console: View {
  let project: UInt64
  let name: String
  @EnvironmentObject private var session: Session
  @Environment(\.dismiss) private var dismiss
  @State private var input = ""
  @State private var closing = false
  @State private var sending = false
  private var tab: Terminal? { session.state?.dock.tabs.first { $0.name == name } }

  func send(_ key: String?, includeText: Bool = false) {
    let text = input
    sending = true
    Task {
      let success = await session.send(
        Command(
          op: "terminal", project: project, name: name, text: includeText ? text : nil, key: key))
      if success && includeText && input == text { input = "" }
      sending = false
    }
  }

  var body: some View {
    VStack(spacing: 10) {
      ScrollView([.horizontal, .vertical]) {
        Text(verbatim: tab?.screen ?? "Terminal closed").textSelection(.enabled)
          .font(.system(size: 12, design: .monospaced)).padding(10)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      .background(Color(white: 0.09))
      if tab?.exited == false {
        ScrollView(.horizontal, showsIndicators: false) {
          HStack {
            ForEach(
              ["interrupt", "escape", "tab", "up", "down", "left", "right", "backspace"], id: \.self
            ) { key in
              Button(key == "interrupt" ? "Ctrl+C" : key.capitalized) { send(key) }
            }
          }.buttonStyle(.bordered).padding(.horizontal)
        }.disabled(sending)
        HStack {
          TextField("Input for \(name)", text: $input, axis: .vertical)
            .autocorrectionDisabled()
            #if os(iOS)
              .textInputAutocapitalization(.never)
            #endif
            .textFieldStyle(.roundedBorder).lineLimit(1...6)
          Button("Paste") { send(nil, includeText: true) }.disabled(input.isEmpty)
          Button {
            send("enter", includeText: !input.isEmpty)
          } label: {
            Image(systemName: "return")
          }
          .buttonStyle(.borderedProminent).accessibilityLabel("Send and press Enter")
        }.disabled(sending).padding(.horizontal).padding(.bottom, 8)
      }
    }
    .navigationTitle(name)
    .toolbar { Button("Close", role: .destructive) { closing = true }.disabled(tab == nil) }
    .confirmationDialog("End this session on the computer?", isPresented: $closing) {
      Button("Close \(name)", role: .destructive) {
        Task {
          if await session.send(Command(op: "close", project: project, name: name)) { dismiss() }
        }
      }
    }
  }
}

struct AgentsView: View {
  let snapshot: Snapshot
  @EnvironmentObject private var session: Session
  @State private var lead = "codex"
  @State private var codex = 1
  @State private var claude = 0
  @State private var goal = ""
  @State private var starting = false
  var body: some View {
    List {
      if let error = snapshot.dock.error { Text(error).foregroundStyle(.orange) }
      if let outlook = snapshot.dock.outlook {
        Section("Status") { AgentSummary(outlook: outlook, teamGoal: snapshot.dock.goal) }
      }
      if let running = snapshot.dock.goal {
        if snapshot.dock.outlook == nil {
          Section("Working toward") { Text(running) }
        }
        if let team = snapshot.dock.team {
          TeamActions(project: snapshot.active, team: team).id(team.id)
        } else {
          Text("Update STORE Code on the computer to manage this team from iPhone.")
            .font(.footnote).foregroundStyle(.secondary)
        }
      } else {
        Section("New team") {
          Picker("Lead", selection: $lead) {
            Text("Codex").tag("codex")
            Text("Claude").tag("claude")
          }
          Stepper("Codex workers · \(codex)", value: $codex, in: 0...(4 - claude))
          Stepper("Claude workers · \(claude)", value: $claude, in: 0...(4 - codex))
          TextField("Team goal", text: $goal, axis: .vertical).lineLimit(2...6)
          Button("Start team on computer") { starting = true }
            .disabled(
              goal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || codex + claude == 0
                || snapshot.dock.starting)
        }
      }
      Section("Orchestrate") {
        if snapshot.dock.agents.isEmpty {
          Text("Start a team or open an agent in Terminal.").foregroundStyle(.secondary)
        }
        ForEach(snapshot.dock.agents) { agent in
          NavigationLink {
            AgentDetail(project: snapshot.active, name: agent.name)
          } label: {
            let report = snapshot.dock.statuses[agent.name]
            VStack(alignment: .leading, spacing: 5) {
              Text(agent.name).font(.headline)
              Text(report?.state.replacingOccurrences(of: "_", with: " ") ?? "Awaiting report")
                .font(.caption.bold()).foregroundStyle(.secondary)
              if let report { Text(report.question ?? report.activity).font(.subheadline) }
            }
          }
        }
      }
    }
    .lotusBackground()
    .navigationTitle("Agents")
    .confirmationDialog(
      "Start \(1+codex+claude) agent sessions on the computer?", isPresented: $starting
    ) {
      Button("Start team") {
        let programs =
          [lead] + Array(repeating: "codex", count: codex)
          + Array(repeating: "claude", count: claude)
        Task {
          await session.send(
            Command(op: "launch", project: snapshot.active, programs: programs, goal: goal))
        }
      }
    } message: {
      Text("Uses your configured CLI accounts and may incur charges.")
    }
  }
}

struct AgentDetail: View {
  let project: UInt64
  let name: String
  @EnvironmentObject private var session: Session
  @State private var bodyText = ""
  var body: some View {
    let dock = session.state?.dock
    List {
      NavigationLink("Open terminal") { Console(project: project, name: name) }
      if let status = dock?.statuses[name] {
        Section(status.state.replacingOccurrences(of: "_", with: " ")) {
          Text(status.activity)
          if let question = status.question { Text(question).foregroundStyle(.orange) }
        }
        if let plan = status.plan {
          Section("Plan") {
            ForEach(plan.indices, id: \.self) { i in Text("\(plan[i].state) · \(plan[i].text)") }
          }
        }
        if let files = status.files {
          Section("Files") { ForEach(files, id: \.self) { path in FileLabel(path: path) } }
        }
        if let checks = status.checks {
          Section("Checks") {
            ForEach(checks.indices, id: \.self) { i in
              VStack(alignment: .leading) {
                Text("\(checks[i].outcome) · \(checks[i].name)")
                if let detail = checks[i].detail { Text(detail).font(.caption) }
              }
            }
          }
        }
      }
      Section("Message agent") {
        TextField("Reply to \(name)", text: $bodyText, axis: .vertical)
        Button("Send to inbox") {
          let text = bodyText
          Task {
            if await session.send(Command(op: "message", project: project, name: name, body: text)),
              bodyText == text
            {
              bodyText = ""
            }
          }
        }.disabled(bodyText.isEmpty)
      }
      Section("Recent messages") {
        ForEach(
          (dock?.messages ?? []).filter { $0.to == name || $0.from == name || $0.to == "all" }
            .reversed()
        ) { message in
          VStack(alignment: .leading) {
            Text("\(message.from) → \(message.to)").font(.caption.bold())
            Text(message.body).textSelection(.enabled)
          }
        }
      }
    }.navigationTitle(name)
  }
}

private struct AgentSummary: View {
  let outlook: AgentOutlook
  let teamGoal: String?

  private var color: Color {
    switch outlook.phase {
    case "working": .green
    case "waiting": .orange
    case "finished": .accentColor
    default: .secondary
    }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      HStack {
        Circle().fill(color).frame(width: 9, height: 9).accessibilityHidden(true)
        Text(outlook.headline).font(.headline)
      }
      Text(outlook.eta).font(.subheadline).foregroundStyle(.secondary)
      if let steps = outlook.progress, steps.total > 0 {
        ProgressView(value: Double(steps.done), total: Double(steps.total)) {
          Text("\(steps.done) of \(steps.total) steps").font(.caption.monospacedDigit())
        }.tint(color)
      }
      if let goal = outlook.goal ?? teamGoal {
        VStack(alignment: .leading, spacing: 4) {
          Text("Working toward").font(.caption.bold()).foregroundStyle(.secondary)
          Text(goal).font(.subheadline).textSelection(.enabled)
        }
      }
      if !outlook.now.isEmpty {
        VStack(alignment: .leading, spacing: 5) {
          Text("Right now").font(.caption.bold()).foregroundStyle(.secondary)
          ForEach(outlook.now, id: \.name) { activity in
            HStack(alignment: .firstTextBaseline) {
              Text(activity.name).font(.caption.monospaced()).foregroundStyle(.secondary)
              Text(activity.task).font(.subheadline).lineLimit(3)
            }
          }
          if outlook.more > 0 { Text("and \(outlook.more) more").font(.caption) }
        }
      }
      Text(outlook.updated ?? "Waiting for the first update").font(.caption)
        .foregroundStyle(.secondary)
    }.padding(.vertical, 4)
  }
}

private struct TeamActions: View {
  let project: UInt64
  let team: TeamControls
  @EnvironmentObject private var session: Session
  @State private var sending = false
  @State private var force = false

  private func send(_ intent: TeamIntent) {
    guard !sending else { return }
    sending = true
    let command = Command(op: "team", project: project, control: team.id, intent: intent)
    Task {
      await session.send(command)
      sending = false
    }
  }

  var body: some View {
    Section {
      switch team.phase {
      case .running:
        Button("End team", role: .destructive) { send(.ask) }
      case .attached:
        Button("Detach team") { send(.detach) }
        Text("The existing terminals will stay open.").font(.footnote).foregroundStyle(.secondary)
      case .busy, .asking:
        HStack {
          ProgressView()
          Text(team.phase == .asking ? "Asking agents to save…" : "Sending message…")
        }
      case .waiting, .overdue, .ready:
        if team.phase == .ready {
          Text("All agents are ready. Ending the team closes their terminals.")
          Button("Are you sure? End team", role: .destructive) { send(.confirm) }
        } else {
          Text("Waiting for \(team.waiting.joined(separator: ", ")) to save.")
            .foregroundStyle(.orange)
        }
        Button("Keep team") { send(.keep) }
        if team.phase == .overdue {
          Button("End without saving", role: .destructive) { force = true }
            .confirmationDialog(
              "End without saving?", isPresented: $force, titleVisibility: .visible
            ) {
              Button("End without saving", role: .destructive) { send(.force) }
              Button("Cancel", role: .cancel) {}
            } message: {
              Text(
                "Closing the team’s terminals now may lose work from agents that haven’t confirmed."
              )
            }
        }
      }
    }.disabled(sending || session.reconnecting)
  }
}
