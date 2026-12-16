import SwiftUI

/// The same four petal layers as crates/app/assets/store-code.svg. Both the
/// startup animation and the character grid use these outlines.
private enum Lotus {
  static let colors = [
    Color(red: 1, green: 0.608, blue: 0.337),
    Color(red: 0.957, green: 0.361, blue: 0.4),
    Color(red: 0.769, green: 0.255, blue: 0.471),
    Color(red: 0.537, green: 0.086, blue: 0.459),
  ]
  static let paths: [Path] = [
    petal(
      64, 7,
      [
        [59, 20, 46, 33, 46, 51], [46, 69, 61, 79, 64, 93],
        [67, 79, 82, 69, 82, 51], [82, 33, 69, 20, 64, 7],
      ]),
    petal(
      16, 32,
      [
        [23, 38, 36, 36, 43, 50], [41, 70, 57, 78, 60, 94],
        [39, 66, 25, 71, 22, 57], [20, 47, 23, 44, 16, 32],
      ]),
    petal(
      3, 67,
      [
        [26, 55, 46, 85, 55, 93], [60, 98, 62, 103],
        [54, 96, 47, 100, 34, 96], [10, 89, 15, 73, 3, 67],
      ]),
    petal(
      4, 89,
      [
        [23, 88, 27, 104, 46, 101], [56, 99, 62.5, 109],
        [51, 121, 34, 120, 22, 113], [12, 107, 11, 96, 4, 89],
      ]),
  ]

  private static func petal(_ x: CGFloat, _ y: CGFloat, _ curves: [[CGFloat]]) -> Path {
    var path = Path()
    path.move(to: CGPoint(x: x, y: y))
    for curve in curves {
      func point(_ i: Int) -> CGPoint { CGPoint(x: curve[i], y: curve[i + 1]) }
      if curve.count == 4 {
        path.addQuadCurve(to: point(2), control: point(0))
      } else {
        path.addCurve(to: point(4), control1: point(0), control2: point(2))
      }
    }
    path.closeSubpath()
    if x != 64 {
      path.addPath(
        path, transform: CGAffineTransform(translationX: 128, y: 0).scaledBy(x: -1, y: 1))
    }
    return path
  }
}

struct LotusSplash: View {
  @Environment(\.accessibilityReduceMotion) private var reduced
  @State private var opened = false

  var body: some View {
    ZStack {
      Color(white: 0.094).ignoresSafeArea()
      VStack(spacing: 16) {
        ZStack {
          ForEach(Lotus.paths.indices, id: \.self) { layer in
            Lotus.paths[layer].fill(Lotus.colors[layer])
              .scaleEffect(opened || reduced ? 1 : 0.72, anchor: .bottom)
              .opacity(opened || reduced ? 1 : 0)
              .animation(
                reduced ? nil : .easeOut(duration: 0.46).delay(Double(layer) * 0.085), value: opened
              )
          }
        }.frame(width: 128, height: 128)
        HStack(spacing: 7) {
          Text("STORE").fontWeight(.semibold)
          Text("Code").fontWeight(.light).foregroundStyle(.secondary)
        }.font(.system(size: 34))
        Rectangle().fill(.white.opacity(0.18)).frame(width: 200, height: 1)
          .scaleEffect(x: opened || reduced ? 1 : 0, y: 1)
        Text("Review what your agents changed").font(.subheadline).foregroundStyle(.secondary)
      }
      .animation(reduced ? nil : .easeInOut(duration: 0.55).delay(0.3), value: opened)
    }
    .onAppear { opened = true }
    .accessibilityElement(children: .ignore).accessibilityLabel("STORE Code")
  }
}

/// Precompute the mask once. Each frame uses a small set of resolved glyphs
/// and animates light from the root of the flower, like desktop Orchestrate.
struct LotusField: View {
  @Environment(\.accessibilityReduceMotion) private var reduced
  @Environment(\.scenePhase) private var phase
  private static let shades = Array(".:-=+*%#")
  private static let columns = 72
  private static let rows = 35
  private struct Cell {
    let x, y, distance: Double
    let layer: Int
  }
  private static let cells: [Cell] = {
    var result = [Cell]()
    for row in 0..<rows {
      for column in 0..<columns {
        let x = (Double(column) + 0.5) * 128 / Double(columns)
        let y = (Double(row) + 0.5) * 128 / Double(rows)
        if let layer = Lotus.paths.lastIndex(where: { $0.contains(CGPoint(x: x, y: y)) }) {
          result.append(Cell(x: x, y: y, distance: hypot(x - 64, y - 108), layer: layer))
        }
      }
    }
    return result
  }()

  var body: some View {
    TimelineView(.animation(minimumInterval: 0.1, paused: reduced || phase != .active)) { clock in
      let t =
        reduced
        ? 0.5 : clock.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 8) / 8
      Canvas { context, size in
        let scale = min(size.width, size.height) / 128
        let font = Font.system(size: scale * 2.9, weight: .semibold, design: .monospaced)
        let glyphs = Lotus.colors.map { color in
          Self.shades.map { char in
            context.resolve(Text(String(char)).font(font).foregroundColor(color))
          }
        }
        let cycle = t * 2 * Double.pi
        for cell in Self.cells {
          let layer = Double(cell.layer)
          let open = 0.5 - 0.5 * cos(cycle - layer * 0.31)
          let angle = (1 - open) * 0.085 * layer * (cell.x < 64 ? 1 : -1)
          let zoom = 0.92 + 0.08 * open
          let x = cell.x - 64
          let y = cell.y - 108
          let position = CGPoint(
            x: size.width / 2 + scale * zoom * (x * cos(angle) - y * sin(angle)),
            y: size.height / 2 + scale * (44 + zoom * (x * sin(angle) + y * cos(angle))))
          let light = 0.5 + 0.5 * sin(cell.distance * 0.11 - cycle * 2 + layer)
          let index = min(Self.shades.count - 1, Int(light * Double(Self.shades.count)))
          context.draw(glyphs[cell.layer][index], at: position)
        }
      }
    }
    .accessibilityHidden(true).allowsHitTesting(false)
  }
}

extension View {
  /// Keep the artwork in the open space below the controls. Lists scroll
  /// over it with opaque row backgrounds so code and status remain legible.
  func lotusBackground() -> some View {
    scrollContentBackground(.hidden)
      .background {
        GeometryReader { bounds in
          let size = min(bounds.size.width * 0.89, bounds.size.height * 0.44)
          ZStack(alignment: .bottom) {
            Color(white: 0.075).ignoresSafeArea()
            LotusField().frame(width: size, height: size).opacity(0.42)
              .padding(.bottom, 8)
          }
        }.ignoresSafeArea(.keyboard)
      }
  }
}
