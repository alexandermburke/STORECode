#if os(iOS)
  import AVFoundation
  import SwiftUI
  import VisionKit

  /// The camera stays on-device. Only parse the STORE Code payload. Scanning a
  /// URL or a different QR format never opens it or starts a connection.
  struct PairScanner: View {
    @Environment(\.dismiss) private var dismiss
    @State private var allowed = false
    @State private var problem: String?
    let accept: (Pairing) -> Void

    var body: some View {
      NavigationStack {
        Group {
          if let problem {
            ContentUnavailableView(
              "Camera unavailable", systemImage: "camera.fill",
              description: Text(problem))
          } else if allowed {
            ScannerView { result in
              switch result {
              case .success(let pair): accept(pair)
              case .failure(let error): problem = error.localizedDescription
              }
            }
            .overlay(alignment: .bottom) {
              Text("Point the camera at the QR code in STORE Code on your computer.")
                .multilineTextAlignment(.center).padding().background(
                  .regularMaterial, in: RoundedRectangle(cornerRadius: 18)
                ).padding()
            }
          } else {
            ProgressView()
          }
        }
        .navigationTitle("Scan QR code")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { Button("Cancel") { dismiss() } }
      }
      .task {
        guard DataScannerViewController.isSupported else {
          problem = "Use Copy code on the computer and paste it on your phone."
          return
        }
        guard await AVCaptureDevice.requestAccess(for: .video),
          DataScannerViewController.isAvailable
        else {
          problem =
            "Allow camera access in Settings for STORE Code, or paste the pairing code instead."
          return
        }
        allowed = true
      }
    }
  }

  private struct ScannerView: UIViewControllerRepresentable {
    let completion: (Result<Pairing, Error>) -> Void
    func makeCoordinator() -> Coordinator { Coordinator(completion) }
    func makeUIViewController(context: Context) -> DataScannerViewController {
      let scanner = DataScannerViewController(
        recognizedDataTypes: [.barcode(symbologies: [.qr])],
        qualityLevel: .balanced, recognizesMultipleItems: false,
        isHighFrameRateTrackingEnabled: false,
        isHighlightingEnabled: true)
      scanner.delegate = context.coordinator
      return scanner
    }
    func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
      guard !scanner.isScanning, !context.coordinator.done else { return }
      do { try scanner.startScanning() } catch {
        let coordinator = context.coordinator
        Task { @MainActor in coordinator.finish(.failure(error)) }
      }
    }
    static func dismantleUIViewController(
      _ scanner: DataScannerViewController, coordinator: Coordinator
    ) {
      scanner.stopScanning()
      scanner.delegate = nil
    }

    @MainActor final class Coordinator: NSObject, DataScannerViewControllerDelegate {
      let completion: (Result<Pairing, Error>) -> Void
      var done = false
      init(_ completion: @escaping (Result<Pairing, Error>) -> Void) {
        self.completion = completion
      }
      func finish(_ result: Result<Pairing, Error>) {
        guard !done else { return }
        done = true
        completion(result)
      }
      func dataScanner(
        _ scanner: DataScannerViewController, didAdd items: [RecognizedItem],
        allItems: [RecognizedItem]
      ) {
        for case .barcode(let barcode) in items {
          guard let payload = barcode.payloadStringValue, let pair = try? Pairing(payload) else {
            continue
          }
          scanner.stopScanning()
          finish(.success(pair))
          return
        }
      }
      func dataScanner(
        _ scanner: DataScannerViewController,
        becameUnavailableWithError error: DataScannerViewController.ScanningUnavailable
      ) {
        finish(.failure(error))
      }
    }
  }
#endif
