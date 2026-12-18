import SwiftUI

struct TeamChatPreview: View {
  let chat: TeamChat
  let messages: [Message]

  var body: some View {
    let update = chat.conversation(in: messages).last { $0.from == chat.lead }
    VStack(alignment: .leading, spacing: 7) {
      Label("Team chat", systemImage: "bubble.left.and.bubble.right")
        .font(.headline).foregroundStyle(Color.accentColor)
      Text("Lead · \(chat.lead)").font(.subheadline.bold())
      Text(update?.body ?? "Ask for a progress update or send the team a message.")
        .font(.subheadline).foregroundStyle(.secondary).lineLimit(3)
    }.padding(.vertical, 5)
  }
}

struct TeamConversation: View {
  let project, run: UInt64
  @EnvironmentObject private var session: Session
  @State private var audience: TeamAudience = .lead
  @State private var text = ""
  @StateObject private var images = ImageDraft()
  @State private var sending = false
  @State private var notice: String?

  private func send(_ recipient: TeamAudience, briefing: Bool = false) {
    guard !sending else { return }
    let command = Command(
      op: "teamMessage", project: project, body: briefing ? TeamChat.briefing : text,
      control: run, audience: recipient, images: briefing ? nil : images.payload)
    sending = true
    notice = nil
    Task {
      defer { sending = false }
      guard await session.send(command) else { return }
      if !briefing {
        text = ""
        images.clear()
      }
      notice = recipient == .lead ? "Sent to the lead" : "Sent to the team"
    }
  }

  var body: some View {
    Group {
      if let snapshot = session.state, snapshot.active == project,
        let team = snapshot.dock.team, let chat = team.chat, chat.id == run
      {
        thread(chat, dock: snapshot.dock)
          .safeAreaInset(edge: .bottom, spacing: 0) {
            composer(chat, team: team, supportsImages: snapshot.dock.imageInput == true)
          }
      } else {
        ContentUnavailableView(
          "This team has ended", systemImage: "person.2.slash",
          description: Text("Return to Agents to see the current team."))
      }
    }
    .navigationTitle("Team chat").navigationBarTitleDisplayMode(.inline)
    .toolbar(.hidden, for: .tabBar)
  }

  private func thread(_ chat: TeamChat, dock: Dock) -> some View {
    let messages = chat.conversation(in: dock.messages)
    return ScrollViewReader { scroll in
      ScrollView {
        LazyVStack(alignment: .leading, spacing: 16) {
          if messages.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
              Label("Lead · \(chat.lead)", systemImage: "person.crop.circle").font(.headline)
              Text("Ask the lead to explain the work, coordinate a change or flag a blocker.")
                .foregroundStyle(.secondary)
            }
          }
          ForEach(messages) { message in
            ChatBubble(message: message, lead: chat.lead).id(message.id)
          }
        }.padding(.horizontal, 16).padding(.vertical, 14)
      }
      .defaultScrollAnchor(.bottom)
      .scrollDismissesKeyboard(.interactively)
      .onChange(of: messages.last?.id) { _, id in
        guard let id else { return }
        if messages.last?.from != "reviewer" { notice = nil }
        withAnimation { scroll.scrollTo(id, anchor: .bottom) }
      }
    }
  }

  @ViewBuilder
  private func composer(_ chat: TeamChat, team: TeamControls, supportsImages: Bool) -> some View {
    VStack(spacing: 10) {
      if !team.acceptsMessages {
        Text(team.phase == .busy ? "Sending a message…" : "The team is wrapping up.")
          .font(.subheadline).foregroundStyle(.secondary)
      } else {
        HStack {
          Text("To").font(.subheadline).foregroundStyle(.secondary)
          Picker("Recipient", selection: $audience) {
            Text("Lead · \(chat.lead)").tag(TeamAudience.lead)
            Text("Team · \(chat.live.count)").tag(TeamAudience.team)
          }.pickerStyle(.segmented).disabled(sending)
        }
        if !chat.canSend(to: audience) {
          Text(audience == .lead ? "The lead is offline." : "No team members are running.")
            .font(.footnote).foregroundStyle(.orange)
        } else if audience == .team {
          Text(chat.live.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
        } else {
          Button("Ask for update", systemImage: "text.bubble") { send(.lead, briefing: true) }
            .font(.subheadline.weight(.medium)).disabled(sending)
        }
        if let notice {
          Text(notice).font(.caption).foregroundStyle(.secondary)
        }
        MessageInput(
          text: $text, images: images,
          placeholder: audience == .lead ? "Message the lead" : "Message the team",
          supportsImages: supportsImages,
          sendLabel: audience == .lead ? "Send to lead" : "Send to team",
          sending: sending
        ) { send(audience) }
        .disabled(!chat.canSend(to: audience))
      }
    }.padding(.horizontal, 12).padding(.vertical, 10).background(.bar)
  }
}

private struct ChatBubble: View {
  let message: Message
  let lead: String
  private var mine: Bool { message.from == "reviewer" }
  private var sender: String {
    if mine {
      let destination = message.batch != nil ? "Team" : message.to == lead ? "Lead" : message.to
      return "You → \(destination)"
    }
    return message.from == lead ? "Lead · \(message.from)" : message.from
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 5) {
      HStack {
        Text(sender).font(.caption.bold()).foregroundStyle(
          message.from == lead ? Color.accentColor : .secondary)
        if let time = message.sentAt {
          Text(time, style: .time).font(.caption2).foregroundStyle(.secondary)
        }
      }
      Text(verbatim: message.body).textSelection(.enabled)
        .padding(.horizontal, 13).padding(.vertical, 10)
        .background(
          mine ? Color.accentColor.opacity(0.24) : Color(white: 0.14),
          in: RoundedRectangle(cornerRadius: 16))
    }.padding(mine ? .leading : .trailing, 24)
      .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
  }
}
