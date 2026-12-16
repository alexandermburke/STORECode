import SwiftUI

enum Location {
  case computer(UInt64, String)
  case device(URL)
  var name: String {
    switch self {
    case .computer(_, let path): return (path as NSString).lastPathComponent
    case .device(let url): return url.lastPathComponent
    }
  }
}

enum DeviceFile {
  static func access(_ url: URL, update: (original: Data, text: String)? = nil) throws -> Data {
    let scoped = url.startAccessingSecurityScopedResource()
    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
    let info = try url.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
    guard info.isRegularFile == true, let bytes = info.fileSize, bytes <= 2 * 1024 * 1024 else {
      throw LinkError("Choose a UTF-8 text file under 2 MiB.")
    }
    let data = try Data(contentsOf: url)
    guard let update else { return data }
    guard data == update.original else {
      throw LinkError("This file changed. Copy your draft before reloading.")
    }
    let bom = Data([0xef, 0xbb, 0xbf])
    var text = update.text.replacingOccurrences(of: "\r\n", with: "\n")
    if data.range(of: Data([13, 10])) != nil {
      text = text.replacingOccurrences(of: "\n", with: "\r\n")
    }
    var output = data.starts(with: bom) ? bom : Data()
    output.append(Data(text.utf8))
    guard output.count <= 2 * 1024 * 1024 else { throw LinkError("File exceeds 2 MiB.") }
    try output.write(to: url, options: .atomic)
    return output
  }
}

struct SourceView: View {
  let location: Location
  @EnvironmentObject private var session: Session
  @State private var original = ""
  @State private var text = ""
  @State private var version = ""
  @State private var bytes = Data()
  @State private var busy = false
  @State private var loaded = false
  @State private var editable = false
  @State private var reading = false
  @State private var images = [Data]()
  @State private var problem: String?
  @State private var confirmReload = false
  @AppStorage("editorSize") private var size = 14.0
  var dirty: Bool { text != original }
  var markdown: Bool {
    ["md", "markdown"].contains((location.name as NSString).pathExtension.lowercased())
  }

  private func load() async {
    busy = true
    defer { busy = false }
    do {
      switch location {
      case .computer(let id, let path):
        let file = try await session.read(
          Command(op: "source", project: id, path: path), as: Source.self)
        editable = file.editable
        text = file.text ?? ""
        version = file.version ?? ""
        images = [file.before, file.image].compactMap { $0 }
      case .device(let url):
        let contents = try await Task.detached { try DeviceFile.access(url) }.value
        guard var raw = String(data: contents, encoding: .utf8), !raw.contains("\0") else {
          throw LinkError("This file isn't UTF-8 text.")
        }
        bytes = contents
        if raw.hasPrefix("\u{feff}") { raw.removeFirst() }
        let other = raw.replacingOccurrences(of: "\r\n", with: "")
        editable = !other.contains("\r") && !(raw.contains("\r\n") && other.contains("\n"))
        text = raw.replacingOccurrences(of: "\r\n", with: "\n")
      }
      original = text
      reading = markdown
      loaded = true
      problem = nil
    } catch { problem = error.localizedDescription }
  }

  private func save() async {
    busy = true
    defer { busy = false }
    let draft = text
    do {
      switch location {
      case .computer(let id, let path):
        let saved = try await session.read(
          Command(op: "save", project: id, path: path, expected: version, text: draft),
          as: Saved.self)
        version = saved.version
      case .device(let url):
        let old = bytes
        bytes = try await Task.detached { try DeviceFile.access(url, update: (old, draft)) }.value
      }
      original = draft
      problem = nil
      if session.draft == draft { session.draft = nil }
    } catch { problem = error.localizedDescription }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      if let problem { Text(problem).foregroundStyle(.orange).padding() }
      if busy { ProgressView().padding() }
      if !images.isEmpty {
        #if os(iOS)
          ScrollView {
            ForEach(images.indices, id: \.self) { index in
              if let image = UIImage(data: images[index]) {
                if images.count > 1 { Text(index == 0 ? "Base" : "Working copy").font(.caption) }
                Image(uiImage: image).resizable().scaledToFit().padding()
              } else {
                Text("Open this image on the computer.")
              }
            }
          }
        #endif
      } else if loaded {
        if !editable { Text("Read only · mixed line endings").font(.caption).padding() }
        if reading {
          ScrollView {
            Text(
              (try? AttributedString(
                markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
                ?? AttributedString(text)
            )
            .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding()
          }
        } else if editable {
          TextEditor(text: $text).font(.system(size: size, design: .monospaced))
            .autocorrectionDisabled()
            #if os(iOS)
              .textInputAutocapitalization(.never)
            #endif
            .padding(.horizontal, 8)
        } else {
          ScrollView {
            Text(verbatim: text).font(.body.monospaced()).textSelection(.enabled).padding()
          }
        }
        HStack {
          Text(dirty ? "Unsaved edits" : location.name).lineLimit(1)
          Spacer()
          if markdown { Button(reading ? "Edit" : "Read") { reading.toggle() } }
          Button("Save") { Task { await save() } }.disabled(!editable || !dirty || busy)
        }.font(.subheadline).padding().background(.bar)
      }
    }
    .navigationTitle(location.name)
    .toolbar {
      Menu {
        Button("Larger text") { size = min(28, size + 1) }
        Button("Smaller text") { size = max(10, size - 1) }
        Button("Reload") { if dirty { confirmReload = true } else { Task { await load() } } }
        if dirty { ShareLink("Share draft", item: text) }
      } label: {
        Image(systemName: "ellipsis.circle")
      }
    }
    .confirmationDialog("Discard your draft and reload?", isPresented: $confirmReload) {
      Button("Discard and reload", role: .destructive) { Task { await load() } }
    }
    .task { if !loaded { await load() } }
    .onDisappear { if dirty { session.draft = text } }
  }
}
