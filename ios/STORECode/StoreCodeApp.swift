import SwiftUI
import UniformTypeIdentifiers

@main
struct StoreCodeApp: App {
  @StateObject private var session = Session()
  var body: some Scene {
    WindowGroup {
      Group {
        if let snapshot = session.state {
          WorkspaceView(snapshot: snapshot)
        } else {
          Welcome()
        }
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
  @State private var picking = false
  @State private var file: URL?

  var body: some View {
    NavigationStack {
      List {
        Section {
          VStack(spacing: 12) {
            Image("Lotus").resizable().scaledToFit().frame(height: 76)
            Text("STORE Code").font(.largeTitle.bold())
            Text("Review changes and direct agents on your Mac.").foregroundStyle(.secondary)
          }
          .multilineTextAlignment(.center).frame(maxWidth: .infinity)
          .padding(.vertical, 24).listRowBackground(Color.clear)
        }
        Section {
          SecureField("Mac pairing code", text: $code).autocorrectionDisabled()
          Button {
            let value = code
            code = ""
            Task { await session.pair(value) }
          } label: {
            Label(
              session.connecting ? "Connecting…" : "Connect to Mac",
              systemImage: "macbook.and.iphone")
          }
          .disabled(code.isEmpty || session.connecting)
        } header: {
          Text("Pair on Wi-Fi")
        } footer: {
          Text(
            "On your Mac, choose iPhone → Pair iPhone in STORE Code. Paste the single-use code here within three minutes. Both devices must be on the same private network."
          )
        }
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
            Label("Open on Mac", systemImage: "desktopcomputer")
          }
          if let warning = snapshot.warning { Text(warning).foregroundStyle(.orange) }
          Section {
            Label("Encrypted connection", systemImage: "lock.fill").foregroundStyle(.secondary)
            Button("Disconnect", role: .destructive) { disconnect = true }
          }
        }
        .navigationTitle("Projects")
        .confirmationDialog("Disconnect from the Mac?", isPresented: $disconnect) {
          Button("Disconnect", role: .destructive) { session.disconnect() }
        } message: {
          Text("Running terminals stay open on the Mac. Reconnect with a new code.")
        }
      }.tabItem { Label("Projects", systemImage: "square.stack.3d.up") }.tag(0)
      NavigationStack { ReviewView(snapshot: snapshot) }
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

struct FilesView: View {
  let snapshot: Snapshot
  @State private var query = ""
  var paths: [String] {
    guard let review = snapshot.review else { return [] }
    return (review.unchanged + review.files.map(\.path)).filter {
      query.isEmpty || $0.localizedCaseInsensitiveContains(query)
    }.sorted()
  }
  var body: some View {
    List(paths, id: \.self) { path in
      NavigationLink {
        SourceView(location: .mac(snapshot.active, path))
      } label: {
        FileLabel(path: path)
      }
    }
    .searchable(text: $query, prompt: "Find a file")
    .navigationTitle(snapshot.current?.name ?? "Files")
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
