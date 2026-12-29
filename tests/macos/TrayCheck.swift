// Local AppKit integration check. Run from the repository root in a logged-in
// session. Creates its own status item, without starting Rust or any provider.
import AppKit

@main @MainActor
struct TrayCheck {
    static func fixture() throws -> [String: Any] {
        let path = URL(fileURLWithPath: "tests/qml/fixtures/panel.json")
        let fixture = try JSONSerialization.jsonObject(with: Data(contentsOf: path)) as! [String: Any]
        let rows = (fixture["rows"] as! [[String: Any]]).map { source -> [String: Any] in
            var row = source
            row["id"] = source["provider"]
            row["name"] = source["provider"]
            row["plan"] = source["plan_label"]
            row["pin"] = "highest"
            row["pinned"] = false
            row["canLaunch"] = true
            row["hint"] = "Refresh"
            row["tabs"] = []
            row["stale"] = false
            row["history"] = ["series": [], "covers": "", "notes": []] as [String: Any]
            return row
        }
        return ["labels": [:], "tip": "Fixture", "primary": "highest", "total": "weighted",
                "language": "auto", "percent": 31, "overview": true, "launching": false,
                "fetching": false, "active": false, "split": true, "errors": [], "issues": [],
                "providers": [], "rows": rows]
    }

    static func main() throws {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        var raw = try fixture()
        func decode() throws -> Model {
            try JSONDecoder().decode(Model.self, from: JSONSerialization.data(withJSONObject: raw))
        }
        let overview = try decode()
        raw["overview"] = false
        let details = try decode()
        raw["rows"] = Array((raw["rows"] as! [[String: Any]]).reversed())
        let tall = try decode()
        let hidden = CommandLine.arguments.contains("--hidden")
        let tray = Tray(model: overview, hidden: hidden) { command, _ in
            switch command {
            case "details": return details
            case "tall": return tall
            default: return nil
            }
        }
        app.delegate = tray
        if hidden {
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                precondition(!tray.popover.isShown)
                tray.item.button?.performClick(nil)
            }
        }
        var firstHeight: CGFloat = 0
        for (index, label) in ["overview", "details", "long", "reopen"].enumerated() {
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.6 + Double(index) * 0.5) {
                guard tray.popover.isShown, let window = tray.popover.contentViewController?.view.window,
                      let bar = tray.item.button?.window else { fatalError("Missing popover or status item") }
                let rect = window.frame
                let height = tray.popover.contentSize.height
                print(label, "status", bar.frame, "panel", rect, "content height", height)
                precondition(bar.screen == window.screen && rect.minX <= bar.frame.midX && rect.maxX >= bar.frame.midX)
                // Window frames include the system shadow.
                precondition(abs(rect.maxY - bar.frame.minY) < 30)
                switch index {
                case 0:
                    firstHeight = height
                    tray.act("details")
                case 1:
                    precondition(height != firstHeight && height < 600)
                    tray.act("tall")
                case 2:
                    precondition(height == 600)
                    tray.item.button?.performClick(nil)
                    precondition(!tray.popover.isShown)
                    tray.act("details")
                    tray.show()
                default:
                    precondition(height < 600)
                    tray.stop()
                    app.terminate(nil)
                }
            }
        }
        app.run()
    }
}
