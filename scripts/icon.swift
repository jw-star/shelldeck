// Draws the app icon. Usage: swift scripts/icon.swift <output.iconset>
import AppKit

let output = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)

func rgb(_ hex: Int) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255,
            blue: CGFloat(hex & 255) / 255, alpha: 1)
}

/// The mark in assets/mark.svg, on its 32-unit grid with y pointing down.
func stroke(_ color: NSColor, _ width: CGFloat, _ draw: (NSBezierPath) -> Void) {
    let path = NSBezierPath()
    path.lineWidth = width
    path.lineCapStyle = .round
    path.lineJoinStyle = .round
    draw(path)
    color.setStroke()
    path.stroke()
}

func wave(_ path: NSBezierPath, _ y: CGFloat) {
    path.move(to: NSPoint(x: 3, y: y))
    path.curve(to: NSPoint(x: 16, y: y), controlPoint1: NSPoint(x: 7, y: y + 2.6), controlPoint2: NSPoint(x: 11, y: y + 2.6))
    path.curve(to: NSPoint(x: 29, y: y), controlPoint1: NSPoint(x: 21, y: y - 2.6), controlPoint2: NSPoint(x: 25, y: y - 2.6))
}

func draw(pixels: Int) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    let context = NSGraphicsContext.current!.cgContext
    context.scaleBy(x: CGFloat(pixels) / 1024, y: CGFloat(pixels) / 1024)
    // Apple's grid: an 824-point plate centred on a 1024-point canvas.
    let plate = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)
    NSGradient(starting: rgb(0x0c1318), ending: rgb(0x2b4453))!.draw(in: plate, angle: 90)
    context.translateBy(x: 232, y: 792)
    context.scaleBy(x: 17.5, y: -17.5)
    stroke(rgb(0xe8b04b), 2.6) { path in
        path.move(to: NSPoint(x: 8, y: 5))
        path.line(to: NSPoint(x: 16, y: 11))
        path.line(to: NSPoint(x: 8, y: 17))
    }
    stroke(rgb(0xd5dde3), 2.6) { path in
        path.move(to: NSPoint(x: 19, y: 17))
        path.line(to: NSPoint(x: 25, y: 17))
    }
    stroke(rgb(0x6ba4cf), 2.6) { wave($0, 22) }
    stroke(rgb(0x3f6d8e), 2.6) { wave($0, 27.5) }
    return bitmap.representation(using: .png, properties: [:])!
}

for points in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let suffix = scale == 2 ? "@2x" : ""
        try draw(pixels: points * scale).write(to: output.appendingPathComponent("icon_\(points)x\(points)\(suffix).png"))
    }
}
