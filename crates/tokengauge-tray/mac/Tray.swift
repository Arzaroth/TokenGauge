import AppKit
import SwiftUI

struct Model: Decodable {
    let labels: [String: String]
    let tip, primary, total, language: String
    let percent: Int?
    let barId: String?
    let overview, launching, fetching, active, split: Bool
    let errors, issues, enabled: [String]
    let providers: [Provider]
    let rows: [Usage]

    func text(_ key: String) -> String { labels[key] ?? key }

    static func decode(_ data: UnsafePointer<CChar>) -> Model? {
        let copy = Data(bytes: data, count: strlen(data))
        do { return try JSONDecoder().decode(Model.self, from: copy) }
        catch {
            NSLog("TokenGauge could not decode the tray model")
            return nil
        }
    }
}

struct Provider: Decodable, Identifiable {
    let id, name: String
    let template: Bool
    let image: Data?
}

struct Usage: Decodable, Identifiable {
    let id, name, pin, updated, hint: String
    let plan, providerId: String?
    let pinned, stale, canLaunch: Bool
    let overview: [Limit]
    let panel: [Group]
    let tabs: [Tab]
    let history: History
}

struct Limit: Decodable {
    let label, value, tone, tooltip, reset: String
    let fraction, marker: Double?
}

struct Tab: Decodable {
    let value, label, heading: String
}

enum SectionKind: String, Decodable { case meters, bars, rows }

struct Group: Decodable {
    let id, title: String
    let kind: SectionKind
    let rows: [Reading]
    let note: String?
}

struct Reading: Decodable {
    let label, value, suffix, badge, badge_tone, footnote, tone, tooltip: String
    let emphasized: Bool
    let fraction: Double?
    let segments: [Segment]
}

struct Segment: Decodable {
    let width, fraction: Double
    let tone: String
}

struct History: Decodable {
    let series: [Series]
    let covers: String
    let notes: [String]
}

struct Series: Decodable, Identifiable {
    let id, label, total_usd, total_tokens, average_usd: String
    let token_summary: String?
    let points: [Point]
    let empty: Bool
}

struct Point: Decodable {
    let full_label, usd, tokens, tone: String
    let fraction: Double
    let partial: Bool
}

typealias Dispatch = @convention(c) (UnsafeMutableRawPointer, UnsafePointer<CChar>,
    UnsafePointer<CChar>) -> UnsafePointer<CChar>?

@_cdecl("tg_can_decode")
func canDecode(_ data: UnsafePointer<CChar>) -> Bool { Model.decode(data) != nil }

@MainActor
@_cdecl("tg_run")
func run(_ context: UnsafeMutableRawPointer, _ dispatch: @escaping Dispatch, _ hidden: Bool) {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let send: (String, String) -> Model? = { key, value in
        dispatch(context, key, value).flatMap(Model.decode)
    }
    guard let model = send("tick", "") else { return }
    let tray = Tray(model: model, hidden: hidden, send: send)
    app.delegate = tray
    app.run()
    tray.stop()
    app.delegate = nil
}

@MainActor
final class Tray: NSObject, NSApplicationDelegate, ObservableObject {
    @Published private(set) var model: Model
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    let popover = NSPopover()
    private let hidden: Bool
    // The catalog is compiled into Rust. Decode each mark only once.
    private(set) var marks: [String: NSImage] = [:]
    private var send: ((String, String) -> Model?)?
    private var timer: Timer?
    private var pendingOpen = false

    init(model: Model, hidden: Bool, send: @escaping (String, String) -> Model?) {
        for provider in model.providers {
            if let data = provider.image, let image = NSImage(data: data) {
                image.size = NSSize(width: 17, height: 17)
                image.isTemplate = provider.template
                marks[provider.id] = image
            }
        }
        self.model = model
        self.hidden = hidden
        self.send = send
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard let button = item.button else { return }
        button.target = self
        button.action = #selector(click)
        button.sendAction(on: [.leftMouseDown, .rightMouseDown])
        button.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        updateButton()
        popover.behavior = .transient
        popover.animates = false
        popover.contentViewController = NSHostingController(rootView: Panel(tray: self))
        popover.contentSize = NSSize(width: Panel.width, height: 300)
        timer = Timer.scheduledTimer(timeInterval: 0.75, target: self, selector: #selector(tick),
                                     userInfo: nil, repeats: true)
        if !hidden { show() }
    }

    func stop() {
        timer?.invalidate()
        send = nil
        popover.close()
        popover.contentViewController = nil
        NSStatusBar.system.removeStatusItem(item)
    }

    private func updateButton() {
        item.button?.image = model.barId.flatMap { marks[$0] }
            ?? NSImage(systemSymbolName: "gauge", accessibilityDescription: "TokenGauge")
        item.button?.title = model.percent.map { " \($0)%" } ?? ""
        item.button?.toolTip = model.tip
    }

    @objc private func tick() {
        act("tick", popover.isShown ? "open" : "")
        if pendingOpen { show() }
    }

    func act(_ key: String, _ value: String = "") {
        guard let next = send?(key, value) else { return }
        model = next
        updateButton()
    }

    @objc func show() {
        // At launch AppKit may have created a button whose menu-bar window
        // still has a zero-height frame. Showing it then silently does nothing.
        pendingOpen = false
        guard let button = item.button, !popover.isShown else { return }
        guard let window = button.window, window.frame.height > 0, window.screen != nil else {
            pendingOpen = true
            return
        }
        // AppKit follows the live button across displays, Spaces and resizes.
        popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        popover.contentViewController?.view.window?.makeKey()
        if popover.isShown { act("open") }
    }

    @objc func click() {
        let event = NSApp.currentEvent
        if event?.type == .rightMouseDown || event?.modifierFlags.contains(.control) == true {
            popover.close()
            let menu = NSMenu()
            for (title, command) in [("Show TokenGauge", "show"), ("Refresh now", "refresh"),
                                     ("Set up fleet sync", "sync"), ("Update TokenGauge", "update"),
                                     ("Quit", "quit")] {
                if command == "sync" || command == "quit" { menu.addItem(.separator()) }
                let entry = menu.addItem(withTitle: model.text(title), action: #selector(choose(_:)),
                                         keyEquivalent: command == "quit" ? "q" : "")
                entry.target = self
                entry.representedObject = command
            }
            item.menu = menu
            item.button?.performClick(nil)
            item.menu = nil
        } else if popover.isShown {
            popover.performClose(nil)
        } else {
            show()
        }
    }

    @objc private func choose(_ entry: NSMenuItem) {
        guard let command = entry.representedObject as? String else { return }
        switch command {
        case "show": perform(#selector(show), with: nil, afterDelay: 0)
        case "quit": NSApp.terminate(nil)
        default: act(command)
        }
    }
}
