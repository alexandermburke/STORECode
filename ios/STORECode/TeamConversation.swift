import AVKit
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
      Text(update?.shown ?? "Ask for a progress update or send the team a message.")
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
        let messages = chat.conversation(in: snapshot.dock.messages)
        VStack(spacing: 0) {
          ChatThread(
            project: project, messages: messages, lead: chat.lead,
            goal: chat.openingGoal(snapshot.dock.goal, in: messages)
          )
          .onChange(of: messages.last?.id) { _, _ in
            if messages.last?.from != "reviewer" { notice = nil }
          }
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

/// Follow replies only while the reader is at the bottom of the conversation.
struct ChatThread: View {
  let project: UInt64
  let messages: [Message]
  var lead: String?
  var goal: String?
  @State private var atBottom = true
  @Environment(\.accessibilityReduceMotion) private var reducedMotion

  var body: some View {
    GeometryReader { viewport in
      ScrollViewReader { scroll in
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 16) {
            if let goal {
              VStack(alignment: .leading, spacing: 5) {
                Label("Team goal", systemImage: "flag").font(.caption.bold()).foregroundStyle(
                  .secondary)
                Text(Linkified.text(goal)).textSelection(.enabled)
              }.padding(12).frame(maxWidth: .infinity, alignment: .leading)
                .background(.thinMaterial, in: RoundedRectangle(cornerRadius: 14))
            }
            if messages.isEmpty {
              if let lead {
                Label("Lead · \(lead)", systemImage: "person.crop.circle").font(.headline)
                Text("Ask the lead for an update or send a change of plan.").foregroundStyle(
                  .secondary)
              } else {
                Text("Send a message to start the conversation.").foregroundStyle(.secondary)
              }
            }
            ForEach(messages) { message in
              ChatBubble(project: project, message: message, lead: lead)
            }
          }
          .padding(.horizontal, 16).padding(.vertical, 14)
          .onGeometryChange(for: Bool.self) { proxy in
            proxy.frame(in: .scrollView).maxY <= viewport.size.height + 30
          } action: {
            atBottom = $0
          }
        }
        .defaultScrollAnchor(.bottom)
        .scrollDismissesKeyboard(.interactively)
        .onChange(of: messages.last?.id) { _, id in
          if let id, atBottom { scroll.scrollTo(id, anchor: .bottom) }
        }
        .overlay(alignment: .bottomTrailing) {
          if !atBottom, let id = messages.last?.id {
            Button {
              withAnimation(reducedMotion ? nil : .easeOut(duration: 0.2)) {
                scroll.scrollTo(id, anchor: .bottom)
              }
            } label: {
              Label("Latest", systemImage: "arrow.down").font(.caption.bold())
                .padding(.horizontal, 14).frame(height: 40).background(
                  .regularMaterial, in: Capsule())
            }.padding(10)
          }
        }
      }
    }
  }
}

private struct ChatBubble: View {
  let project: UInt64
  let message: Message
  let lead: String?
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
      Text(Linkified.text(message.shown)).textSelection(.enabled)
        .padding(.horizontal, 13).padding(.vertical, 10)
        .background(
          mine ? Color.accentColor.opacity(0.24) : Color(white: 0.14),
          in: RoundedRectangle(cornerRadius: 16))
      SharedImages(project: project, message: message)
    }.padding(mine ? .leading : .trailing, 24)
      .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
  }
}

/// Images an agent named in a message, loaded from the computer when shown.
struct SharedImages: View {
  let project: UInt64
  let message: Message

  var body: some View {
    let count = min(message.images ?? 0, 4)
    let videos = Array((message.videos ?? []).prefix(4).enumerated())
    if count > 0 || !videos.isEmpty {
      ScrollView(.horizontal, showsIndicators: false) {
        HStack(spacing: 8) {
          ForEach(0..<count, id: \.self) { index in
            SharedImageTile(project: project, message: message.id, index: index)
          }
          ForEach(videos, id: \.offset) { item in
            SharedVideoTile(
              project: project, message: message.id, index: item.offset, video: item.element)
          }
        }
      }
    }
  }
}

/// Web links in message text become tappable. File paths stay plain text,
/// since those files live on the computer.
enum Linkified {
  static func text(_ string: String) -> AttributedString {
    var out = AttributedString(string)
    guard let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue)
    else { return out }
    let all = NSRange(string.startIndex..., in: string)
    for match in detector.matches(in: string, range: all) {
      guard let url = match.url, let range = Range(match.range, in: string) else { continue }
      let written = string[range].lowercased()
      guard
        written.hasPrefix("http://") || written.hasPrefix("https://") || written.hasPrefix("www.")
      else { continue }
      guard let lower = AttributedString.Index(range.lowerBound, within: out),
        let upper = AttributedString.Index(range.upperBound, within: out)
      else { continue }
      out[lower..<upper].link = url
      out[lower..<upper].underlineStyle = .single
    }
    return out
  }
}

private struct SharedVideoPart: Decodable {
  let data: String
  let offset, total: UInt64
}

/// Downloaded videos, kept in Caches while the app runs.
@MainActor private enum SharedVideoCache {
  static var files = [String: URL]()
}

/// A video an agent named. Tap to download it in parts, then play it.
private struct SharedVideoTile: View {
  let project, message: UInt64
  let index: Int
  let video: SharedVideoInfo
  @EnvironmentObject private var session: Session
  @State private var file: URL?
  @State private var progress: Double?
  @State private var problem: String?
  @State private var playing = false
  private var key: String { "\(session.current?.id ?? "")-\(project)-\(message)-\(index)" }

  var body: some View {
    Button {
      if file != nil {
        playing = true
      } else if progress == nil {
        Task { await download() }
      }
    } label: {
      VStack(alignment: .leading, spacing: 6) {
        ZStack {
          Color(white: 0.1)
          if let progress {
            ProgressView(value: progress).progressViewStyle(.circular)
          } else {
            Image(systemName: "play.circle.fill").font(.system(size: 38))
              .foregroundStyle(.white, Color.accentColor)
          }
        }
        .frame(height: 84)
        VStack(alignment: .leading, spacing: 2) {
          Text(video.name).font(.caption.weight(.medium)).lineLimit(1)
          Text(problem ?? caption).font(.caption2).foregroundStyle(.secondary).lineLimit(2)
        }
        .padding(.horizontal, 8).padding(.bottom, 6)
      }
    }
    .buttonStyle(.plain)
    .frame(width: 200)
    .background(Color(white: 0.14))
    .clipShape(RoundedRectangle(cornerRadius: 10))
    .accessibilityLabel("Video \(video.name)")
    .onAppear { file = SharedVideoCache.files[key] }
    .fullScreenCover(isPresented: $playing) {
      if let file { SharedVideoPlayer(url: file, name: video.name) }
    }
  }

  private var caption: String {
    if file != nil { return "Tap to play" }
    if let progress { return "Downloading \(Int(progress * 100))%" }
    return "Tap to download"
  }

  private func download() async {
    problem = nil
    progress = 0
    let requestKey = key
    let ext = video.ext.flatMap { ["mp4", "mov", "m4v", "webm"].contains($0) ? $0 : nil } ?? "mp4"
    let target = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
      .appendingPathComponent("shared-video-\(key).\(ext)")
    do {
      try? FileManager.default.removeItem(at: target)
      FileManager.default.createFile(atPath: target.path, contents: nil)
      let handle = try FileHandle(forWritingTo: target)
      defer { try? handle.close() }
      var offset: UInt64 = 0
      var expectedSize: UInt64?
      while true {
        let part = try await session.read(
          Command(op: "messageVideo", project: project, id: message, index: index, offset: offset),
          as: SharedVideoPart.self)
        guard requestKey == key, part.offset == offset, part.total <= 500 * 1024 * 1024,
          expectedSize == nil || expectedSize == part.total,
          let data = Data(base64Encoded: part.data), !data.isEmpty,
          offset + UInt64(data.count) <= part.total
        else {
          throw LinkError("This video can't be downloaded.")
        }
        expectedSize = part.total
        try handle.write(contentsOf: data)
        offset += UInt64(data.count)
        progress = Double(offset) / Double(part.total)
        if offset == part.total { break }
      }
      SharedVideoCache.files[key] = target
      file = target
      progress = nil
      playing = true
    } catch {
      try? FileManager.default.removeItem(at: target)
      progress = nil
      problem = error.localizedDescription
    }
  }
}

/// Full screen player with a share button to save the video.
private struct SharedVideoPlayer: View {
  let url: URL
  let name: String
  @Environment(\.dismiss) private var dismiss
  @State private var player: AVPlayer?

  var body: some View {
    NavigationStack {
      VideoPlayer(player: player)
        .background(.black)
        .ignoresSafeArea(edges: .bottom)
        .navigationTitle(name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
          ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
          ToolbarItem(placement: .primaryAction) { ShareLink(item: url) }
        }
    }
    .onAppear {
      let next = AVPlayer(url: url)
      player = next
      next.play()
    }
    .onDisappear { player?.pause() }
  }
}

private struct SharedImageReply: Decodable { let image: String }

/// Keep loaded images while the app runs so snapshots don't refetch them.
@MainActor private enum SharedImageCache {
  static let images: NSCache<NSString, UIImage> = {
    let cache = NSCache<NSString, UIImage>()
    cache.totalCostLimit = 48 * 1024 * 1024
    return cache
  }()
}

private struct SharedImageTile: View {
  let project, message: UInt64
  let index: Int
  @EnvironmentObject private var session: Session
  @State private var image: UIImage?
  @State private var problem: String?
  @State private var showing = false
  private var key: NSString {
    "\(session.current?.id ?? "")-\(project)-\(message)-\(index)" as NSString
  }

  var body: some View {
    Group {
      if let image {
        Button {
          showing = true
        } label: {
          Image(uiImage: image).resizable().scaledToFill()
        }.buttonStyle(.plain)
      } else if let problem {
        Text(problem).font(.caption).foregroundStyle(.secondary).padding(8)
      } else {
        ProgressView()
      }
    }
    .frame(width: 168, height: 112)
    .background(Color(white: 0.14))
    .clipShape(RoundedRectangle(cornerRadius: 10))
    .accessibilityLabel("Image \(index + 1) from this message")
    .task(id: key) { await load() }
    .fullScreenCover(isPresented: $showing) {
      if let image { SharedImageViewer(image: image) }
    }
  }

  private func load() async {
    let requestKey = key
    if let cached = SharedImageCache.images.object(forKey: requestKey) {
      image = cached
      return
    }
    do {
      let reply = try await session.read(
        Command(op: "messageImage", project: project, id: message, index: index),
        as: SharedImageReply.self)
      guard let data = Data(base64Encoded: reply.image), let decoded = UIImage(data: data) else {
        throw LinkError("This image can't be shown.")
      }
      guard !Task.isCancelled, requestKey == key else { return }
      SharedImageCache.images.setObject(
        decoded, forKey: requestKey, cost: Int(decoded.size.width * decoded.size.height * 4))
      image = decoded
      problem = nil
    } catch {
      problem = error.localizedDescription
    }
  }
}

/// Full screen. Pinch or double-tap to zoom.
private struct SharedImageViewer: View {
  let image: UIImage
  @Environment(\.dismiss) private var dismiss
  @State private var scale: CGFloat = 1

  var body: some View {
    NavigationStack {
      Image(uiImage: image).resizable().scaledToFit()
        .scaleEffect(scale)
        .gesture(MagnifyGesture().onChanged { scale = min(max($0.magnification, 1), 6) })
        .onTapGesture(count: 2) { withAnimation { scale = scale > 1 ? 1 : 2.5 } }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(.black)
        .toolbar {
          ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
          ToolbarItem(placement: .primaryAction) {
            ShareLink(
              item: Image(uiImage: image),
              preview: SharePreview("Image", image: Image(uiImage: image)))
          }
        }
    }
  }
}
