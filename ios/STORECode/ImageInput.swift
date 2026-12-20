import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

// Resize, rotate and strip metadata. Allow three JPEGs up to 1.5 MiB each in the 8 MiB frame.
enum ImageExport {
  static func jpeg(_ data: Data) throws -> Data {
    guard data.count <= 40 * 1024 * 1024,
      let source = CGImageSourceCreateWithData(data as CFData, nil)
    else { throw LinkError("Choose a readable image under 40 MB.") }
    for size in [2400, 1600, 1024] {
      let options: [CFString: Any] = [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: size,
      ]
      guard let frame = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
      else { break }
      let output = NSMutableData()
      guard
        let encoder = CGImageDestinationCreateWithData(
          output, UTType.jpeg.identifier as CFString, 1, nil)
      else { break }
      CGImageDestinationAddImage(
        encoder, frame,
        [
          kCGImageDestinationLossyCompressionQuality: 0.9,
          kCGImageDestinationBackgroundColor: UIColor.white.cgColor,
        ] as CFDictionary)
      if CGImageDestinationFinalize(encoder), output.length <= 1536 * 1024 {
        return output as Data
      }
    }
    throw LinkError("This image couldn’t be prepared. Try a smaller photo or screenshot.")
  }

  static func read(_ url: URL) throws -> Data {
    let access = url.startAccessingSecurityScopedResource()
    defer { if access { url.stopAccessingSecurityScopedResource() } }
    guard let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize,
      size <= 40 * 1024 * 1024
    else { throw LinkError("Choose an image under 40 MB.") }
    return try jpeg(Data(contentsOf: url, options: .mappedIfSafe))
  }
}

@MainActor
final class ImageDraft: ObservableObject {
  struct Attachment: Identifiable {
    let id = UUID()
    let data: Data
    let thumbnail: UIImage
  }
  @Published private(set) var items = [Attachment]()
  @Published private(set) var loading = false
  @Published var error: String?
  var available: Int { 3 - items.count }
  var payload: [Data]? { items.isEmpty ? nil : items.map(\.data) }

  func remove(_ id: UUID) { items.removeAll { $0.id == id } }
  func clear() { items = [] }

  func add(_ prepare: @escaping () async throws -> Data) async {
    guard !loading, available > 0 else { return }
    loading = true
    defer { loading = false }
    do {
      let bytes = try await prepare()
      guard
        let thumbnail = await UIImage(data: bytes)?.byPreparingThumbnail(
          ofSize: CGSize(width: 180, height: 180))
      else { throw LinkError("Couldn’t preview this image.") }
      items.append(Attachment(data: bytes, thumbnail: thumbnail))
    } catch { self.error = error.localizedDescription }
  }
}

struct ImagePickerButton: View {
  @ObservedObject var draft: ImageDraft
  @State private var photos = false
  @State private var files = false
  @State private var selection = [PhotosPickerItem]()

  var body: some View {
    Menu {
      Button("Photo Library", systemImage: "photo.on.rectangle") { photos = true }
      Button("Choose from Files", systemImage: "folder") { files = true }
      Button("Paste image", systemImage: "doc.on.clipboard") {
        Task {
          await draft.add {
            guard let image = UIPasteboard.general.image else {
              throw LinkError("Copy an image before choosing Paste image.")
            }
            return try await Task.detached(priority: .userInitiated) {
              guard let bytes = image.pngData() else {
                throw LinkError("Can’t read the copied image.")
              }
              return try ImageExport.jpeg(bytes)
            }.value
          }
        }
      }
    } label: {
      Image(systemName: "plus.circle").font(.title2).frame(width: 40, height: 44)
    }
    .accessibilityLabel("Attach image")
    .disabled(draft.available == 0 || draft.loading)
    .photosPicker(
      isPresented: $photos, selection: $selection, maxSelectionCount: max(1, draft.available),
      selectionBehavior: .ordered, matching: .images
    )
    .onChange(of: selection) { _, next in
      guard !next.isEmpty else { return }
      selection = []
      Task {
        for photo in next {
          await draft.add {
            guard let data = try await photo.loadTransferable(type: Data.self) else {
              throw LinkError("The selected photo is unavailable.")
            }
            return try await Task.detached(priority: .userInitiated) { try ImageExport.jpeg(data) }
              .value
          }
        }
      }
    }
    .fileImporter(isPresented: $files, allowedContentTypes: [.image], allowsMultipleSelection: true)
    { result in
      do {
        let urls = try result.get()
        guard urls.count <= draft.available else {
          throw LinkError("Attach up to three images per message.")
        }
        Task {
          for url in urls {
            await draft.add {
              try await Task.detached(priority: .userInitiated) { try ImageExport.read(url) }.value
            }
          }
        }
      } catch { draft.error = error.localizedDescription }
    }
    .alert(
      "Image attachment",
      isPresented: Binding(get: { draft.error != nil }, set: { if !$0 { draft.error = nil } })
    ) {
      Button("OK", role: .cancel) {}
    } message: {
      Text(draft.error ?? "")
    }
  }
}

struct ImagePreviews: View {
  @ObservedObject var draft: ImageDraft
  var body: some View {
    if !draft.items.isEmpty || draft.loading {
      HStack(spacing: 12) {
        ForEach(draft.items) { item in
          Image(uiImage: item.thumbnail).resizable().scaledToFill().frame(width: 62, height: 62)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .overlay(alignment: .topTrailing) {
              Button {
                draft.remove(item.id)
              } label: {
                Image(systemName: "xmark.circle.fill").font(.title3)
                  .symbolRenderingMode(.palette).foregroundStyle(.white, .black)
                  .frame(width: 36, height: 36)
              }.accessibilityLabel("Remove image").offset(x: 11, y: -11)
            }
        }
        if draft.loading { ProgressView() }
        Spacer()
      }.padding(.top, 8).padding(.horizontal, 8)
    }
  }
}

private struct DroppedImage: Transferable {
  let jpeg: Data

  static var transferRepresentation: some TransferRepresentation {
    DataRepresentation(importedContentType: .image) { data in
      DroppedImage(jpeg: try ImageExport.jpeg(data))
    }
  }
}

private struct ImageDrop: ViewModifier {
  @ObservedObject var draft: ImageDraft
  let enabled: Bool
  @State private var targeted = false

  func body(content: Content) -> some View {
    content
      .overlay {
        if targeted && enabled {
          RoundedRectangle(cornerRadius: 16).stroke(Color.accentColor, lineWidth: 2)
            .allowsHitTesting(false)
        }
      }
      .dropDestination(for: DroppedImage.self) { images, _ in
        guard enabled, !draft.loading, !images.isEmpty else { return false }
        guard images.count <= draft.available else {
          draft.error = "Attach up to three images per message."
          return false
        }
        Task {
          for image in images { await draft.add { image.jpeg } }
        }
        return true
      } isTargeted: {
        targeted = $0
      }
  }
}

extension View {
  func imageDrop(_ draft: ImageDraft, enabled: Bool) -> some View {
    modifier(ImageDrop(draft: draft, enabled: enabled))
  }

  // Release the shortcut as soon as the field has focus so slash commands type normally.
  func slashToFocus(_ focus: FocusState<Bool>.Binding, enabled: Bool = true) -> some View {
    background {
      if enabled && !focus.wrappedValue {
        Button("Focus message") { focus.wrappedValue = true }
          .keyboardShortcut("/", modifiers: [])
          .frame(width: 0, height: 0).clipped().accessibilityHidden(true)
      }
    }
  }
}

struct MessageInput: View {
  @Binding var text: String
  @ObservedObject var images: ImageDraft
  let placeholder: String
  let supportsImages: Bool
  let sendLabel: String
  let sending: Bool
  var terminal = false
  var icon = "arrow.up"
  let send: () -> Void
  @FocusState private var focused: Bool

  var body: some View {
    VStack(spacing: 8) {
      ImagePreviews(draft: images)
      HStack(alignment: .bottom, spacing: 4) {
        if supportsImages { ImagePickerButton(draft: images) }
        TextField(placeholder, text: $text, axis: .vertical)
          .focused($focused)
          .lineLimit(1...5).autocorrectionDisabled().textInputAutocapitalization(.never)
          .padding(.vertical, 11).padding(.leading, supportsImages ? 0 : 10)
        Button(action: send) {
          if sending {
            ProgressView().frame(width: 44, height: 44)
          } else {
            Image(systemName: icon).font(.system(size: 16, weight: .bold))
              .foregroundStyle(.white).frame(width: 32, height: 32)
              .background(Color.accentColor, in: Circle())
              .frame(width: 44, height: 44)
          }
        }
        .disabled(
          images.loading
            || (!terminal && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
              && images.items.isEmpty)
        )
        .accessibilityLabel(sendLabel)
      }
    }
    .imageDrop(images, enabled: supportsImages && !sending)
    .slashToFocus($focused, enabled: !terminal && !sending)
    .disabled(sending)
    .padding(4).background(.thinMaterial, in: RoundedRectangle(cornerRadius: 23))
    .overlay(RoundedRectangle(cornerRadius: 23).stroke(.quaternary))
  }
}
