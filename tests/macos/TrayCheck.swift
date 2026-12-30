// Compile alongside the production Swift files. Rust writes this recording
// from the shared cache fixture. Never launch a provider or read user data.
import AppKit
import SwiftUI

@main @MainActor
struct TrayCheck {
    // Events go only to this window. No global pointer, accessibility permission
    // or external application is involved.
    static func click(_ view: NSView, _ x: CGFloat, _ top: CGFloat) {
        let window = view.window!
        let point = view.convert(NSPoint(x: x, y: view.isFlipped ? top : view.bounds.height - top), to: nil)
        func event(_ type: NSEvent.EventType) -> NSEvent {
            NSEvent.mouseEvent(with: type, location: point, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
        }
        NSApp.postEvent(event(.leftMouseUp), atStart: true)
        window.sendEvent(event(.leftMouseDown))
    }

    static func pixels(_ view: NSView) -> Data {
        view.layoutSubtreeIfNeeded()
        let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)!
        view.cacheDisplay(in: view.bounds, to: bitmap)
        return bitmap.representation(using: .png, properties: [:])!
    }

    static func checkLayout(_ tray: Tray, _ rows: [[String: Any]]) throws {
        precondition(tray.marks.count == tray.model.providers.count)
        precondition(tray.marks["codex"]?.isTemplate == true)
        precondition(tray.marks["claude"]?.isTemplate == false)
        let panel = Panel(tray: tray)
        let bar = tray.model.rows[1].panel.first { $0.kind == .bars }!.rows[0]
        func height(_ kind: SectionKind) -> CGFloat {
            NSHostingView(rootView: panel.reading(bar, kind).frame(width: 324)).fittingSize.height
        }
        precondition(height(.bars) == height(.rows) + 6 && height(.bars) < height(.meters))

        // Render even the rows below the fold. Each field must affect the
        // actual pixels. Two identical renders must be stable as a control.
        let host = NSHostingView(rootView: AnyView(EmptyView()))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 324, height: 80),
                              styleMask: .borderless, backing: .buffered, defer: false)
        window.contentView = host
        for row in rows {
            for group in row["panel"] as! [[String: Any]] {
                let kind = SectionKind(rawValue: group["kind"] as! String)!
                for line in group["rows"] as! [[String: Any]] {
                    func draw(_ input: [String: Any]) throws -> Data {
                        let data = try JSONSerialization.data(withJSONObject: input)
                        let reading = try JSONDecoder().decode(Reading.self, from: data)
                        host.rootView = AnyView(panel.reading(reading, kind).frame(width: 324))
                        return pixels(host)
                    }
                    let expected = try draw(line)
                    let control = try draw(line)
                    precondition(expected == control)
                    for key in ["label", "value", "suffix", "badge", "footnote"] where line[key] as? String != "" {
                        var changed = line
                        changed[key] = "X"
                        let actual = try draw(changed)
                        precondition(actual != expected, "Missing \(key) in \(kind) row")
                    }
                    if kind == .bars {
                        var changed = line
                        changed["fraction"] = 0.25
                        let actual = try draw(changed)
                        precondition(actual != expected, "Missing share bar")
                    }
                }
            }
        }
    }

    static func main() throws {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let path = URL(fileURLWithPath: CommandLine.arguments[1])
        var raw = try JSONSerialization.jsonObject(with: Data(contentsOf: path)) as! [String: Any]
        func decode() throws -> Model {
            try JSONDecoder().decode(Model.self, from: JSONSerialization.data(withJSONObject: raw))
        }
        let overview = try decode()
        let original = raw["rows"] as! [[String: Any]]
        func variant(_ index: Int, _ field: String, _ replacement: Any) throws -> Model {
            var rows = original
            rows[index][field] = replacement
            raw["rows"] = rows
            defer { raw["rows"] = original }
            return try decode()
        }
        // Vary one field at a time in the live popover. Dropping the mark,
        // always showing the fallback or drawing the wrong provider fails.
        var variants = [
            "claude": try variant(0, "providerId", "codex"),
            "codex": try variant(1, "providerId", "claude"),
            "name": try variant(1, "name", "Changed"),
            "restore": overview
        ]
        raw["overview"] = false
        let details = try decode()
        variants["details"] = details
        variants["detailIcon"] = try variant(1, "providerId", "claude")
        var groups = original[1]["panel"] as! [[String: Any]]
        var readings = groups[0]["rows"] as! [[String: Any]]
        readings[0]["value"] = "0%"
        groups[0]["rows"] = readings
        variants["amount"] = try variant(1, "panel", groups)
        let hidden = CommandLine.arguments.contains("--hidden")
        var actions: [String] = []
        let tray = Tray(model: overview, hidden: hidden) { command, value in
            if command == "overview" {
                actions.append(value)
                return value == "true" ? overview : details
            }
            return variants[command]
        }
        try checkLayout(tray, original)
        app.delegate = tray
        if hidden {
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                precondition(!tray.popover.isShown)
                tray.item.button?.performClick(nil)
            }
        }
        var firstHeight: CGFloat = 0
        var detailHeight: CGFloat = 0
        for (index, label) in ["overview", "codex", "claude", "history", "settings", "back", "reopen"].enumerated() {
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.6 + Double(index) * 0.5) {
                guard tray.popover.isShown, let view = tray.popover.contentViewController?.view, let window = view.window,
                      let bar = tray.item.button?.window else { fatalError("Missing popover or status item") }
                let rect = window.frame
                let height = tray.popover.contentSize.height
                print(label, "status", bar.frame, "panel", rect, "content height", height)
                precondition(bar.screen == window.screen && rect.minX <= bar.frame.midX && rect.maxX >= bar.frame.midX)
                // Window frames include the system shadow.
                precondition(abs(rect.maxY - bar.frame.minY) < 30)
                @MainActor func assertDrawn(_ field: String, restore: String) {
                    let before = pixels(view)
                    tray.act(field)
                    precondition(pixels(view) != before, "No rendered change for \(field)")
                    tray.act(restore)
                }
                precondition(tray.model.primary == "claude" && tray.model.percent == 68)
                precondition(tray.item.button?.image === tray.marks["claude"])
                switch index {
                case 0:
                    firstHeight = height
                    for field in ["claude", "codex", "name"] { assertDrawn(field, restore: "restore") }
                    click(view, 60, 194)
                case 1:
                    precondition(actions == ["false"] && height == 600)
                    for field in ["detailIcon", "amount"] { assertDrawn(field, restore: "details") }
                    click(view, 54, 22)
                case 2:
                    precondition(height != firstHeight && height < 600)
                    detailHeight = height
                    click(view, 302, 22)
                case 3:
                    precondition(height < detailHeight)
                    click(view, 330, 22)
                case 4:
                    precondition(height == 600)
                    click(view, 330, 22)
                case 5:
                    precondition(height == detailHeight)
                    tray.item.button?.performClick(nil)
                    precondition(!tray.popover.isShown)
                    tray.show()
                default:
                    precondition(height == detailHeight)
                    tray.stop()
                    app.terminate(nil)
                }
            }
        }
        app.run()
    }
}
