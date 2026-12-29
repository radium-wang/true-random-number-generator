// Draw at each icon resolution so small sizes keep the waveform legible.
import AppKit
import CoreGraphics
import Foundation

let destination = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let rgb = CGColorSpace(name: CGColorSpace.sRGB)!
func color(_ hex: Int, _ alpha: Double = 1) -> CGColor {
  let channels = [16, 8, 0].map { CGFloat((hex >> $0) & 255) / 255 }
  return CGColor(colorSpace: rgb, components: channels + [alpha])!
}

func render(points: Int, density: Int) throws {
  let size = points * density
  let ctx = CGContext(
    data: nil, width: size, height: size, bitsPerComponent: 8,
    bytesPerRow: size * 4, space: rgb, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
  let scale = CGFloat(size) / 1024
  ctx.scaleBy(x: scale, y: scale)
  let field = CGPath(
    roundedRect: CGRect(x: 96, y: 96, width: 832, height: 832),
    cornerWidth: 192, cornerHeight: 192, transform: nil)
  ctx.saveGState()
  ctx.setShadow(
    offset: CGSize(width: 0, height: -18 * scale), blur: 28 * scale, color: color(0x061628, 0.26))
  ctx.setFillColor(color(0x00645F))
  ctx.addPath(field)
  ctx.fillPath()
  ctx.restoreGState()
  ctx.addPath(field)
  ctx.clip()
  let gradient = CGGradient(
    colorsSpace: rgb,
    colors: [color(0x1BBCA1), color(0x007C77), color(0x003645), color(0x062133)] as CFArray,
    locations: [0, 0.38, 0.79, 1])!
  ctx.drawLinearGradient(
    gradient, start: CGPoint(x: 330, y: 970), end: CGPoint(x: 700, y: 60),
    options: [.drawsAfterEndLocation, .drawsBeforeStartLocation])
  let halo = CGGradient(
    colorsSpace: rgb,
    colors: [color(0x42FFF6, 0.32), color(0x2BEACC, 0)] as CFArray, locations: [0, 1])!
  ctx.drawRadialGradient(
    halo, startCenter: CGPoint(x: 428, y: 546), startRadius: 0,
    endCenter: CGPoint(x: 428, y: 546), endRadius: 390, options: [])
  ctx.addPath(field)
  ctx.setStrokeColor(color(0xFFFFFF, 0.20))
  ctx.setLineWidth(8)
  ctx.strokePath()

  let small = size <= 36
  let heights: [CGFloat] =
    small ? [0, -1, 2, 0, -2, 1, 0] : [0, -1, -2, 0, 2, 4, 1, -2, -4, -1, 1, 2, 0]
  let gap: CGFloat = small ? 92 : 51
  for (i, y) in heights.enumerated() {
    let x = 512 + (CGFloat(i) - CGFloat(heights.count - 1) / 2) * gap
    if !small {
      for j in -5...5 {
        let dy = abs(CGFloat(j) - y)
        if dy == 0 { continue }
        let w = 1.0 - abs(Double(i - 6)) / 12.0 - abs(Double(j)) / 14.0
        let radius = 4.0 + w * 7.0 + (dy == 1 ? 3.0 : 0)
        let center = 512 + CGFloat(j) * gap
        ctx.setFillColor(color(0x9DFDF0, (0.25 + w * 0.44) / max(1.0, dy / 3.0)))
        ctx.fillEllipse(
          in: CGRect(x: x - radius, y: center - radius, width: radius * 2, height: radius * 2))
      }
    }
    let center = 512 + y * gap
    let r: CGFloat = small ? 38 : 21
    if abs(y) > 1 || (i > 0 && i < heights.count - 1) {
      ctx.saveGState()
      ctx.setLineCap(.round)
      ctx.setLineWidth(r * 1.5)
      ctx.move(to: CGPoint(x: x, y: 512 - y * gap * 0.20))
      ctx.addLine(to: CGPoint(x: x, y: center))
      ctx.setStrokeColor(color(0xA1FFF0, small ? 0.86 : 0.64))
      ctx.strokePath()
      ctx.restoreGState()
    }
    ctx.saveGState()
    ctx.setShadow(offset: .zero, blur: 20 * scale, color: color(0x79FFDE, 0.68))
    ctx.setFillColor(color(i == 5 && !small ? 0xE4FF90 : 0xFAFFFC))
    ctx.fillEllipse(in: CGRect(x: x - r, y: center - r, width: r * 2, height: r * 2))
    ctx.restoreGState()
  }
  let png = NSBitmapImageRep(cgImage: ctx.makeImage()!).representation(
    using: .png, properties: [:])!
  let name = "icon_\(points)x\(points)" + (density == 1 ? "" : "@2x") + ".png"
  try png.write(to: destination.appendingPathComponent(name))
}
for points in [16, 32, 128, 256, 512] {
  for density in [1, 2] { try render(points: points, density: density) }
}
