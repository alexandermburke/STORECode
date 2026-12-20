import SwiftUI

struct TerminalsView: View {
  let snapshot: Snapshot
  @EnvironmentObject private var session: Session
  var body: some View {
    List {
      if let error = snapshot.dock.error { Text(error).foregroundStyle(.orange) }
      if snapshot.dock.tabs.isEmpty && !snapshot.dock.starting {
        ContentUnavailableView(
          "No open terminals", systemImage: "terminal",
          description: Text("Tap + to start a shell, Codex or Claude on your computer.")
        )
        .listRowBackground(Color.clear)
      }
      Section(snapshot.current?.name ?? "Sessions") {
        if snapshot.dock.starting { ProgressView() }
        ForEach(snapshot.dock.tabs) { tab in
          NavigationLink {
            Console(project: snapshot.active, name: tab.name)
          } label: {
            HStack(spacing: 12) {
              Image(systemName: tab.program == "shell" ? "terminal" : "person.2")
                .foregroundStyle(tab.exited ? Color.secondary : Color.accentColor)
                .frame(width: 32, height: 32).background(
                  .quaternary, in: RoundedRectangle(cornerRadius: 9))
              VStack(alignment: .leading, spacing: 4) {
                Text(tab.name).font(.headline)
                Text(tab.exited ? "Exited" : tab.title).font(.caption)
                  .lineLimit(1).truncationMode(.middle).foregroundStyle(.secondary)
              }
            }.padding(.vertical, 4)
          }
        }
      }
    }
    .navigationTitle("Terminal")
    .toolbar {
      if snapshot.agentOptions != nil { ModelSettingsLink() }
      Menu {
        ForEach(["Shell", "Codex", "Claude"], id: \.self) { program in
          Button(program, systemImage: program == "Shell" ? "terminal" : "person.2") {
            let project = snapshot.active
            Task {
              await session.send(
                Command(op: "launch", project: project, programs: [program.lowercased()]))
            }
          }
        }
      } label: {
        Image(systemName: "plus")
      }
      .accessibilityLabel("New terminal").disabled(snapshot.dock.starting)
    }
  }
}

private struct ModelSettingsLink: View {
  var body: some View {
    NavigationLink {
      ModelSettingsView()
    } label: {
      Label("Models", systemImage: "slider.horizontal.3")
    }
    .accessibilityLabel("Model, effort and speed")
  }
}

private struct ModelSettingsView: View {
  @EnvironmentObject private var session: Session
  @State private var saving = false

  var body: some View {
    Form {
      if let state = session.state, let options = state.agentOptions {
        Section {
          Text(
            "Applies to new sessions and teams across all projects on \(session.current?.name ?? "this computer"). Running sessions keep their settings."
          )
          .font(.subheadline).foregroundStyle(.secondary)
        }
        ForEach(["Codex", "Claude"], id: \.self) { provider in
          Section(provider) {
            ForEach(options.filter { $0.provider == provider }) { row in
              if row.available {
                Menu {
                  ForEach(row.choices) { choice in
                    Button {
                      let command = Command(
                        op: "setAgentOption", project: state.active,
                        provider: provider, field: row.field, value: choice.id)
                      saving = true
                      Task {
                        await session.send(command)
                        saving = false
                      }
                    } label: {
                      if choice.id == row.selected {
                        Label(choice.label, systemImage: "checkmark")
                      } else {
                        Text(choice.label)
                      }
                    }
                  }
                } label: {
                  LabeledContent(row.field) {
                    HStack(spacing: 6) {
                      Text(row.label)
                      Image(systemName: "chevron.up.chevron.down").font(.caption)
                    }
                  }
                }
                .disabled(saving)
              } else {
                LabeledContent(
                  row.field, value: row.field == "Model" ? "Waiting for CLI" : "Unavailable"
                )
                .foregroundStyle(.secondary)
              }
            }
          }
        }
        Section {
          Text(
            "CLI default uses the settings on your computer. Higher speeds can use more of your plan or incur extra charges."
          )
          .font(.footnote).foregroundStyle(.secondary)
        }
      }
    }
    .navigationTitle("Models")
    .navigationBarTitleDisplayMode(.inline)
  }
}

// Wrap selectable output on the phone. Leave the desktop terminal size alone.
private struct TerminalOutput: View, Equatable {
  let screen: String
  let size: Int

  @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

  static func == (lhs: Self, rhs: Self) -> Bool { lhs.screen == rhs.screen && lhs.size == rhs.size }

  private var styled: AttributedString {
    var result = AttributedString()
    for (index, line) in screen.split(separator: "\n", omittingEmptySubsequences: false)
      .enumerated()
    {
      if index > 0 { result.append(AttributedString("\n")) }
      var row = AttributedString(String(line))
      let start = line.drop(while: { $0.isWhitespace })
      if start.hasPrefix("› ") || start.hasPrefix("$ ") {
        row.foregroundColor = .cyan
      } else if start.hasPrefix("• ") {
        row.foregroundColor = Color(white: 1)
        row.inlinePresentationIntent = .stronglyEmphasized
      } else if start.hasPrefix("└") || start.hasPrefix("│") {
        row.foregroundColor = Color(white: 0.76)
      }
      result.append(row)
    }
    return result
  }

  private var output: some View {
    ScrollView(.vertical) {
      Text(styled)
        .textSelection(.enabled)
        .font(.system(size: CGFloat(size) * scale, design: .monospaced))
        .lineSpacing(4).foregroundStyle(Color(white: 0.92))
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16).padding(.vertical, 14)
    }
    .defaultScrollAnchor(.bottom)
    .scrollDismissesKeyboard(.interactively)
    .background(Color(white: 0.075))
  }

  var body: some View {
    if #available(iOS 18.0, *) {
      output.defaultScrollAnchor(.topLeading, for: .alignment)
    } else {
      output
    }
  }
}

struct Console: View {
  let project: UInt64
  let name: String
  @EnvironmentObject private var session: Session
  @Environment(\.dismiss) private var dismiss
  @State private var input = ""
  @AppStorage("terminalFontSize") private var fontSize = 15
  @StateObject private var images = ImageDraft()
  @State private var showKeys = false
  @State private var closing = false
  @State private var sending = false
  private var tab: Terminal? { session.state?.dock.tabs.first { $0.name == name } }

  private var empty: Bool { input.isEmpty && images.items.isEmpty }
  private var pasteOnly: Bool { tab?.program == "shell" && !images.items.isEmpty }

  private func send(_ key: String?, includeText: Bool = false) {
    guard !sending, !images.loading else { return }
    let text = input
    let command = Command(
      op: "terminal", project: project, name: name,
      text: includeText ? text : nil, key: key, images: includeText ? images.payload : nil)
    sending = true
    Task {
      let success = await session.send(command)
      if success && includeText {
        if input == text { input = "" }
        images.clear()
      }
      sending = false
    }
  }

  var body: some View {
    TerminalOutput(screen: tab?.screen ?? "Terminal closed", size: fontSize)
      .equatable()
      .safeAreaInset(edge: .bottom, spacing: 0) {
        if tab?.exited == false {
          VStack(spacing: 6) {
            if showKeys {
              ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                  ForEach(
                    ["interrupt", "escape", "tab", "up", "down", "left", "right", "backspace"],
                    id: \.self
                  ) { key in
                    Button(key == "interrupt" ? "Ctrl+C" : key.capitalized) { send(key) }
                      .buttonStyle(.bordered).font(.caption.monospaced())
                  }
                }
              }.disabled(sending)
            }
            if pasteOnly {
              Text("Tap to insert paths. Press Return separately to run.").font(.caption)
                .foregroundStyle(.secondary)
            }
            MessageInput(
              text: $input, images: images, placeholder: "Input for \(name)",
              supportsImages: session.state?.dock.imageInput == true,
              sendLabel: pasteOnly ? "Insert image paths" : "Send and press Enter",
              sending: sending, terminal: true,
              icon: pasteOnly ? "doc.on.clipboard" : empty ? "return" : "arrow.up"
            ) {
              send(pasteOnly ? nil : "enter", includeText: !empty)
            }
          }.padding(.horizontal, 12).padding(.vertical, 8).background(.bar)
        }
      }
      .navigationTitle(name).navigationBarTitleDisplayMode(.inline)
      .toolbar(.hidden, for: .tabBar)
      .toolbar {
        Button {
          showKeys.toggle()
        } label: {
          Image(systemName: showKeys ? "keyboard.chevron.compact.down" : "keyboard")
        }.accessibilityLabel(showKeys ? "Hide terminal keys" : "Show terminal keys")
        Menu {
          Button("Paste without Enter", systemImage: "doc.on.clipboard") {
            send(nil, includeText: true)
          }
          .disabled(empty || sending || images.loading)
          Button("Interrupt (Ctrl+C)", systemImage: "stop.circle") { send("interrupt") }.disabled(
            sending)
          Picker("Text size", selection: $fontSize) {
            Text("Small").tag(13)
            Text("Standard").tag(15)
            Text("Large").tag(18)
          }
          Divider()
          Button("Close session", systemImage: "xmark.circle", role: .destructive) {
            closing = true
          }
        } label: {
          Image(systemName: "ellipsis.circle")
        }
        .accessibilityLabel("Session actions").disabled(tab == nil)
      }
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
  @StateObject private var goalImages = ImageDraft()
  @State private var launching = false
  @State private var starting = false
  @FocusState private var goalFocused: Bool
  @AppStorage("teamUsageAcknowledged") private var teamUsageAcknowledged = false
  var body: some View {
    List {
      if let error = snapshot.dock.error { Text(error).foregroundStyle(.orange) }
      if let chat = snapshot.dock.team?.chat {
        Section {
          NavigationLink {
            TeamConversation(project: snapshot.active, run: chat.id)
          } label: {
            TeamChatPreview(chat: chat, messages: snapshot.dock.messages)
          }
        }
      }
      if let outlook = snapshot.dock.outlook {
        Section("Status") { AgentSummary(outlook: outlook, teamGoal: snapshot.dock.goal) }
        if let result = outlook.result { FinalUpdateSection(result: result) }
      }
      if let running = snapshot.dock.goal {
        if snapshot.dock.outlook == nil {
          Section("Working toward") { Text(running).textSelection(.enabled) }
        }
        if let team = snapshot.dock.team {
          if team.chat == nil {
            Text("Update STORE Code on the computer to enable team chat.")
              .font(.footnote).foregroundStyle(.secondary)
          }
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
          VStack {
            ImagePreviews(draft: goalImages)
            HStack(alignment: .top, spacing: 4) {
              if snapshot.dock.imageInput == true {
                ImagePickerButton(draft: goalImages).buttonStyle(.borderless)
              }
              TextField("Team goal", text: $goal, axis: .vertical).focused($goalFocused).lineLimit(
                2...6
              ).padding(
                .vertical, 10)
            }
          }
          .imageDrop(goalImages, enabled: snapshot.dock.imageInput == true && !launching)
          .slashToFocus($goalFocused, enabled: !launching)
          .disabled(launching)
          Button("Start team on computer") { starting = true }
            .disabled(
              goal.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || codex + claude == 0
                || snapshot.dock.starting || goalImages.loading || launching)
        }
      }
      UsageSection(usage: snapshot.usage)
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
              HStack {
                Text(agent.name).font(.headline)
                if agent.name == snapshot.dock.team?.chat?.lead {
                  Text("Lead").font(.caption.bold()).foregroundStyle(Color.accentColor)
                }
              }
              Text(report?.state.replacingOccurrences(of: "_", with: " ") ?? "Awaiting report")
                .font(.caption.bold()).foregroundStyle(.secondary)
              if let report {
                Text(report.question ?? report.activity).font(.subheadline).textSelection(.enabled)
              }
            }
          }
        }
      }
    }
    .lotusBackground()
    .navigationTitle("Agents")
    .toolbar { if snapshot.agentOptions != nil { ModelSettingsLink() } }
    .confirmationDialog(
      "Start \(1+codex+claude) agent sessions on the computer?", isPresented: $starting
    ) {
      Button("Start team") {
        teamUsageAcknowledged = true
        let programs =
          [lead] + Array(repeating: "codex", count: codex)
          + Array(repeating: "claude", count: claude)
        let command = Command(
          op: "launch", project: snapshot.active, programs: programs, goal: goal,
          images: goalImages.payload)
        launching = true
        Task {
          if await session.send(command) { goalImages.clear() }
          launching = false
        }
      }
    } message: {
      if teamUsageAcknowledged {
        Text("Uses your configured CLI accounts and may incur charges.")
      } else {
        Text(
          "Team mode uses tokens faster because each agent works and coordinates with the team. Your configured CLI accounts may incur charges."
        )
      }
    }
  }
}

struct AgentDetail: View {
  let project: UInt64
  let name: String
  @EnvironmentObject private var session: Session
  @State private var bodyText = ""
  @StateObject private var images = ImageDraft()
  @State private var sending = false
  @State private var showingInfo = false

  var body: some View {
    Group {
      if let dock = session.state?.dock, session.state?.active == project {
        let thread = AgentThread(name: name, dock: dock)
        VStack(spacing: 0) {
          if let assignment = thread.assignment {
            VStack(alignment: .leading, spacing: 5) {
              Text("Assignment · From \(assignment.from == "reviewer" ? "you" : assignment.from)")
                .font(.caption.bold()).foregroundStyle(Color.accentColor)
              ScrollView {
                Text(Linkified.text(assignment.shown)).font(.subheadline)
                  .frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                SharedImages(project: project, message: assignment)
              }.scrollBounceBehavior(.basedOnSize).frame(maxHeight: 120)
            }.padding(.horizontal, 16).padding(.vertical, 8).background(.bar)
          }
          if let status = dock.statuses[name] {
            Button {
              showingInfo = true
            } label: {
              HStack {
                Text(status.question ?? status.activity).font(.subheadline)
                  .multilineTextAlignment(.leading).lineLimit(2)
                Spacer()
                Image(systemName: "chevron.right").font(.caption)
              }.padding(.horizontal, 16).padding(.vertical, 8)
            }.foregroundStyle(status.question == nil ? Color.secondary : Color.orange)
          }
          ChatThread(project: project, messages: thread.messages)
          if dock.agents.contains(where: { $0.name == name }) {
            reply(dock)
          } else {
            Text("Session ended").foregroundStyle(.secondary).padding()
          }
        }
        .sheet(isPresented: $showingInfo) {
          NavigationStack {
            details(dock, activity: thread.activity)
              .navigationTitle("Agent details").navigationBarTitleDisplayMode(.inline)
              .toolbar { Button("Done") { showingInfo = false } }
          }
        }
      }
    }
    .navigationTitle(name).navigationBarTitleDisplayMode(.inline)
    .toolbar(.hidden, for: .tabBar)
    .toolbar {
      NavigationLink {
        Console(project: project, name: name)
      } label: {
        Label("Open terminal", systemImage: "terminal")
      }
      Button("Agent details", systemImage: "info.circle") { showingInfo = true }
    }
  }

  private func details(_ dock: Dock, activity: [Message]) -> some View {
    List {
      if let status = dock.statuses[name] {
        Section(status.state.replacingOccurrences(of: "_", with: " ")) {
          Text(status.activity)
          if let question = status.question { Text(question).foregroundStyle(.orange) }
        }
        if let summary = status.summary {
          Section("Final update") { Text(summary).textSelection(.enabled) }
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
      if !activity.isEmpty {
        Section("Team activity") {
          ForEach(activity) { message in
            VStack(alignment: .leading, spacing: 5) {
              Text("\(message.from) → \(message.to)").font(.caption.bold())
              if let time = message.sentAt {
                Text(time.formatted(date: .abbreviated, time: .standard))
                  .font(.caption).foregroundStyle(.secondary)
              }
              Text(Linkified.text(message.shown)).textSelection(.enabled)
              SharedImages(project: project, message: message)
            }
          }
        }
      }
      if activity.isEmpty && dock.statuses[name] == nil {
        Text("Waiting for the first report.").foregroundStyle(.secondary)
      }
    }.textSelection(.enabled)
  }

  private func reply(_ dock: Dock) -> some View {
    MessageInput(
      text: $bodyText, images: images, placeholder: "Reply to \(name)",
      supportsImages: dock.imageInput == true, sendLabel: "Send to inbox", sending: sending
    ) {
      let text = bodyText
      let command = Command(
        op: "message", project: project, name: name, body: text, images: images.payload)
      sending = true
      Task {
        if await session.send(command) {
          if text == bodyText { bodyText = "" }
          images.clear()
        }
        sending = false
      }
    }.padding(.horizontal, 12).padding(.vertical, 8).background(.bar)
  }
}

private struct FinalUpdateSection: View {
  let result: AgentOutlook.FinalUpdate
  var body: some View {
    Section("Final update") {
      ForEach(result.notes, id: \.name) { note in
        VStack(alignment: .leading, spacing: 4) {
          Text(note.name).font(.caption.bold()).foregroundStyle(.secondary)
          Text(note.text).font(.subheadline).textSelection(.enabled)
        }
      }
      ForEach(result.failing.indices, id: \.self) { i in
        let failure = result.failing[i]
        VStack(alignment: .leading, spacing: 4) {
          Text("Failing · \(failure.name)").font(.caption.bold()).foregroundStyle(.red)
          Text(failure.check).font(.caption.monospaced()).textSelection(.enabled)
          if let detail = failure.detail {
            Text(detail).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
          }
        }
      }
    }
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
              Text(activity.task).font(.subheadline).textSelection(.enabled)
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
