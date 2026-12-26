import SwiftUI
import UniformTypeIdentifiers

@main
struct StoreCodeApp: App {
  @StateObject private var session = Session()
  @Environment(\.scenePhase) private var phase
  @Environment(\.accessibilityReduceMotion) private var reduced
  @State private var intro = true

  private func reveal() {
    withAnimation(reduced ? nil : .easeOut(duration: 0.28)) { intro = false }
  }

  var body: some Scene {
    WindowGroup {
      Group {
        if let snapshot = session.state {
          WorkspaceView(snapshot: snapshot).id(session.current?.id)
        } else {
          Welcome()
        }
      }
      .disabled(session.reconnecting || session.lost != nil || intro)
      .accessibilityHidden(intro)
      .overlay {
        if session.reconnecting {
          ZStack {
            Color.black.opacity(0.55).ignoresSafeArea()
            VStack(spacing: 16) {
              ProgressView()
              Text("Connecting to \(session.current?.name ?? "computer")…").font(.headline)
              Text(
                "Keep both devices on the same network. If you restarted STORE Code on the desktop, choose Resume in Settings."
              )
              .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
              Button("Choose another computer") { session.select(nil) }
            }.padding(24).frame(maxWidth: 320).background(
              .regularMaterial, in: RoundedRectangle(cornerRadius: 24))
          }
        }
      }
      .overlay {
        if let lost = session.lost, let computer = session.current {
          ZStack {
            Color.black.opacity(0.55).ignoresSafeArea()
            VStack(spacing: 16) {
              Text("Pair \(computer.name) again").font(.headline)
              Text(lost)
                .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
              Button("Pair again") { session.select(nil) }.buttonStyle(.borderedProminent)
              Button("Forget \(computer.name)", role: .destructive) { session.forget(computer.id) }
            }.padding(24).frame(maxWidth: 320).background(
              .regularMaterial, in: RoundedRectangle(cornerRadius: 24))
          }
        }
      }
      .overlay {
        if intro {
          LotusSplash().onTapGesture { reveal() }.transition(.opacity)
            .task {
              try? await Task.sleep(for: .milliseconds(reduced ? 450 : 1850))
              if !Task.isCancelled { reveal() }
            }
        }
      }
      .onChange(of: phase, initial: true) { _, next in
        if next == .active { session.setActive(true) }
        if next == .background { session.setActive(false) }
      }
      .environmentObject(session)
      .preferredColorScheme(.dark)
      .tint(.accentColor)
      .alert(
        "STORE Code",
        isPresented: Binding(
          get: { session.problem != nil }, set: { if !$0 { session.problem = nil } })
      ) {
        Button("OK", role: .cancel) {}
      } message: {
        Text(session.problem ?? "")
      }
    }
  }
}

struct Welcome: View {
  @EnvironmentObject private var session: Session
  @State private var code = ""
  @State private var scanning = false
  @State private var scanned: Pairing?
  @State private var confirming = false
  @State private var renaming: Pairing?
  @State private var newName = ""
  @State private var forgetting: Pairing?
  @State private var picking = false
  @State private var file: URL?

  var body: some View {
    NavigationStack {
      List {
        Section {
          VStack(spacing: 12) {
            LotusField()
              .frame(maxWidth: 300).frame(height: session.computers.saved.isEmpty ? 210 : 92)
              .accessibilityHidden(true)
            HStack(spacing: 7) {
              Text("STORE").fontWeight(.semibold)
              Text("Code").fontWeight(.light).foregroundStyle(.secondary)
            }.font(.largeTitle)
          }
          .multilineTextAlignment(.center).frame(maxWidth: .infinity)
          .padding(.bottom, 8).listRowBackground(Color.clear)
        }
        if !session.computers.saved.isEmpty {
          Section("Your computers") {
            ForEach(session.computers.saved, id: \.id) { machine in
              HStack {
                Button {
                  session.select(machine.id)
                } label: {
                  HStack(spacing: 12) {
                    Image(systemName: machine.platform == "Windows" ? "pc" : "desktopcomputer")
                      .frame(width: 26)
                    VStack(alignment: .leading, spacing: 3) {
                      Text(machine.name).font(.headline).foregroundStyle(.primary)
                      Text("\(machine.platform) · \(machine.host)").font(.caption).foregroundStyle(
                        .secondary)
                    }
                    Spacer()
                  }.contentShape(Rectangle())
                }.buttonStyle(.borderless)
                Menu {
                  Button("Rename") {
                    newName = machine.name
                    renaming = machine
                  }
                  Button("Forget", role: .destructive) { forgetting = machine }
                } label: {
                  Image(systemName: "ellipsis.circle")
                }
                .accessibilityLabel("Manage \(machine.name)").buttonStyle(.borderless)
              }
            }
          }.disabled(session.connecting)
        }
        Section {
          #if os(iOS)
            Button {
              scanning = true
            } label: {
              Label("Scan QR code", systemImage: "qrcode.viewfinder").font(.headline)
            }
          #endif
          DisclosureGroup("Enter code manually") {
            SecureField("Computer pairing code", text: $code).autocorrectionDisabled()
            Button("Connect") {
              let value = code
              code = ""
              Task { await session.pair(value) }
            }.disabled(code.isEmpty)
          }
          if session.connecting { ProgressView("Connecting…") }
        } header: {
          Text("Pair a computer")
        } footer: {
          Text(
            "On Windows or Mac, open STORE Code → Settings → Pair iPhone. Scan within three minutes on the same private network."
          )
        }.disabled(session.connecting)
        Section("On this device") {
          Button {
            picking = true
          } label: {
            Label("Open text or Markdown", systemImage: "folder")
          }
          if let draft = session.draft {
            NavigationLink("Recover unsaved draft") {
              ScrollView { Text(draft).font(.body.monospaced()).textSelection(.enabled).padding() }
                .toolbar { ShareLink(item: draft) }
            }
          }
        }
      }
      .scrollContentBackground(.hidden)
      .background(Color(white: 0.075))
      #if os(iOS)
        .sheet(isPresented: $scanning, onDismiss: { confirming = scanned != nil }) {
          PairScanner { pair in
            scanned = pair
            scanning = false
          }
        }
      #endif
      .confirmationDialog(
        "Pair with \(scanned?.host ?? "computer")?", isPresented: $confirming,
        titleVisibility: .visible
      ) {
        Button("Pair computer") {
          guard let pair = scanned else { return }
          scanned = nil
          Task {
            do { try await session.pair(pair) } catch {
              session.problem = error.localizedDescription
            }
          }
        }
        Button("Cancel", role: .cancel) { scanned = nil }
      } message: {
        Text("Confirm this address matches the computer showing the QR code.")
      }
      .alert(
        "Rename computer",
        isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } }),
        presenting: renaming
      ) { machine in
        TextField("Computer name", text: $newName)
        Button("Save") { session.rename(machine.id, to: newName) }
        Button("Cancel", role: .cancel) {}
      }
      .confirmationDialog(
        "Forget this computer?",
        isPresented: Binding(get: { forgetting != nil }, set: { if !$0 { forgetting = nil } }),
        presenting: forgetting
      ) { machine in
        Button("Forget \(machine.name)", role: .destructive) { session.forget(machine.id) }
      } message: { _ in
        Text(
          "Removes the saved pairing from this iPhone. To revoke access on the computer, choose Stop and Forget iPhone there."
        )
      }
      .fileImporter(isPresented: $picking, allowedContentTypes: [.data]) { result in
        switch result {
        case .success(let url): file = url
        case .failure(let error): session.problem = error.localizedDescription
        }
      }
      .navigationDestination(item: $file) { url in SourceView(location: .device(url)) }
    }
  }
}

struct WorkspaceView: View {
  @EnvironmentObject private var session: Session
  let snapshot: Snapshot
  @State private var activeTab = 0
  @State private var disconnect = false
  var body: some View {
    TabView(selection: $activeTab) {
      NavigationStack {
        List {
          Section {
            ForEach(snapshot.projects) { project in
              Button {
                Task {
                  if await session.send(Command(op: "select", project: project.id)) {
                    activeTab = 1
                  }
                }
              } label: {
                HStack {
                  Image(
                    systemName: project.id == snapshot.active ? "checkmark.circle.fill" : "folder")
                  VStack(alignment: .leading) {
                    Text(project.name).font(.headline).foregroundStyle(.primary)
                    Text(project.branch).font(.caption.monospaced()).foregroundStyle(.secondary)
                  }
                  Spacer()
                  Text("\(project.pending) pending").font(.subheadline).foregroundStyle(.secondary)
                }
              }
            }
          } header: {
            Label(
              session.current?.name ?? "Computer",
              systemImage: session.current?.platform == "Windows" ? "pc" : "desktopcomputer")
          }
          UsageSection(usage: snapshot.usage)
          if let warning = snapshot.warning { Text(warning).foregroundStyle(.orange) }
          Section {
            Label("Encrypted connection", systemImage: "lock.fill").foregroundStyle(.secondary)
            Button {
              session.select(nil)
            } label: {
              Label("Switch or add computer", systemImage: "arrow.left.arrow.right")
            }
            Button("Forget this computer", role: .destructive) { disconnect = true }
          }
        }
        .lotusBackground()
        .navigationTitle("Projects")
        .confirmationDialog("Forget this computer?", isPresented: $disconnect) {
          Button("Forget", role: .destructive) {
            if let id = session.current?.id { session.forget(id) }
          }
        } message: {
          Text(
            "Running terminals stay open. Pair again to reconnect to this computer."
          )
        }
      }.tabItem { Label("Projects", systemImage: "square.stack.3d.up") }.tag(0)
      NavigationStack { ReviewView() }
        .id(snapshot.active).tabItem { Label("Review", systemImage: "arrow.left.arrow.right") }.tag(
          1)
      NavigationStack { FilesView(snapshot: snapshot) }
        .id(snapshot.active).tabItem { Label("Files", systemImage: "folder") }.tag(2)
      NavigationStack { TerminalsView(snapshot: snapshot) }
        .id(snapshot.active).tabItem { Label("Terminal", systemImage: "terminal") }.tag(3)
      NavigationStack { AgentsView(snapshot: snapshot) }
        .id(snapshot.active).tabItem { Label("Agents", systemImage: "person.3") }.tag(4)
    }
  }
}

/// Match the desktop colors for Claude and Codex limits.
struct UsageSection: View {
  let usage: [ProviderUsage]?

  private func color(_ used: Double) -> Color {
    if used >= 90 { return .red }
    return used >= 70 ? .orange : .accentColor
  }

  var body: some View {
    if let usage {
      Section("Usage") {
        ForEach(usage) { provider in
          VStack(alignment: .leading, spacing: 8) {
            Text(provider.name).font(.headline)
            ForEach(provider.windows) { window in
              ProgressView(value: min(max(window.used, 0), 100), total: 100) {
                HStack {
                  Text(window.label)
                  Spacer()
                  Text("\(Int(window.used))% used").monospacedDigit()
                }.font(.subheadline)
              } currentValueLabel: {
                if let resets = window.resets { Text("Resets in \(resets)") }
              }
              .tint(color(window.used))
            }
            if let note = provider.note {
              Text(note).font(.caption).foregroundStyle(.secondary)
            }
          }.padding(.vertical, 4)
        }
      }
    }
  }
}

struct FileLabel: View {
  let path: String
  var body: some View {
    VStack(alignment: .leading, spacing: 3) {
      Text((path as NSString).lastPathComponent).font(.headline).lineLimit(1)
      if path.contains("/") {
        Text((path as NSString).deletingLastPathComponent).font(.caption).foregroundStyle(
          .secondary
        ).lineLimit(1).truncationMode(.middle)
      }
    }
  }
}
