// Draws the background of the disk image window. Usage: swift scripts/dmg-background.swift assets/dmg
// The icon positions are in assets/dmg/settings.py.
import AppKit

let output = URL(fileURLWithPath: CommandLine.arguments[1])
// Taller than the window, so that no edge shows when the title bar is smaller than expected.
let size = NSSize(width: 640, height: 480)

func rgb(_ hex: Int, _ alpha: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255,
            blue: CGFloat(hex & 255) / 255, alpha: alpha)
}

func text(_ string: String, y: CGFloat, size points: CGFloat, weight: NSFont.Weight, color: NSColor) {
    let line = NSAttributedString(string: string, attributes: [
        .font: NSFont.systemFont(ofSize: points, weight: weight), .foregroundColor: color,
    ])
    line.draw(at: NSPoint(x: (size.width - line.size().width) / 2, y: y))
}

func wave(y: CGFloat, height: CGFloat, color: NSColor) {
    let path = NSBezierPath()
    path.move(to: NSPoint(x: 0, y: y))
    path.curve(to: NSPoint(x: 320, y: y), controlPoint1: NSPoint(x: 100, y: y + height), controlPoint2: NSPoint(x: 220, y: y + height))
    path.curve(to: NSPoint(x: 640, y: y), controlPoint1: NSPoint(x: 420, y: y - height), controlPoint2: NSPoint(x: 540, y: y - height))
    path.line(to: NSPoint(x: 640, y: size.height))
    path.line(to: NSPoint(x: 0, y: size.height))
    path.close()
    color.setFill()
    path.fill()
}

/// The prompt sign of the app icon, grown into an arrow.
func arrow() {
    let path = NSBezierPath()
    path.lineWidth = 7
    path.lineCapStyle = .round
    path.lineJoinStyle = .round
    path.move(to: NSPoint(x: 268, y: 190))
    path.line(to: NSPoint(x: 368, y: 190))
    path.move(to: NSPoint(x: 346, y: 166))
    path.line(to: NSPoint(x: 372, y: 190))
    path.line(to: NSPoint(x: 346, y: 214))
    rgb(0xe0a03a).setStroke()
    path.stroke()
}

func draw(scale: Int) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(size.width) * scale, pixelsHigh: Int(size.height) * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    bitmap.size = size
    let context = NSGraphicsContext(bitmapImageRep: bitmap)!.cgContext
    // Points, with y pointing down.
    context.translateBy(x: 0, y: size.height)
    context.scaleBy(x: 1, y: -1)
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
    NSGradient(starting: rgb(0xfbfbf7), ending: rgb(0xeeede5))!.draw(in: NSRect(origin: .zero, size: size), angle: 90)
    wave(y: 366, height: 26, color: rgb(0x6ba4cf, 0.20))
    wave(y: 392, height: -22, color: rgb(0x3f6d8e, 0.20))
    text("把 ShellDeck 拖到 Applications（应用程序）", y: 42, size: 20, weight: .semibold, color: rgb(0x1c2a33))
    arrow()
    text("第一次打开被系统拦下时：点“完成”，再到", y: 302, size: 12, weight: .regular, color: rgb(0x4a5a64))
    text("系统设置 → 隐私与安全性 → 仍要打开", y: 321, size: 12, weight: .medium, color: rgb(0x1c2a33))
    return bitmap.representation(using: .png, properties: [:])!
}

try draw(scale: 1).write(to: output.appendingPathComponent("background.png"))
try draw(scale: 2).write(to: output.appendingPathComponent("background@2x.png"))
