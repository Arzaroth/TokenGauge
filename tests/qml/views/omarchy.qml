import QtQuick
import Harness
import "Widget" as Widget

PanelCheck {
    name: "Omarchy panel"
    Widget.Panel { id: panel }

    function button(name) { return items(panel).find(v => v.tooltipText === name) }

    Component.onCompleted: run("panel.json", body => {
        Registry.find("--json").answer(JSON.stringify(snapshot(body)), "", 0)
        return overview
    })

    function overview() {
        const all = items(panel)
        ok("Overview title", all.some(v => v.title === "Overview"))
        checkSummary(all)
        button("Start session · Local").clicked()
        ok("Local start command", Registry.find("--launch='Local'"))
        const bar = panel.barText
        const tip = panel.barTooltip
        const value = all.find(v => v.text === "38%")
        moveTo(value)
        equal("hover reveals usage", value.opacity, 1)
        equal("hover targets Codex", panel.provider.provider, "Codex")
        equal("hover keeps bar", panel.barText, bar)
        moveTo(all.find(v => v.title === "Overview"))
        equal("leaving hides usage", value.opacity, 0)
        equal("hover leaves no selection", panel.provider.provider, "Claude")
        panel.selectProvider(1)
        equal("selection keeps bar", panel.barText, bar)
        equal("selection keeps tooltip", panel.barTooltip, tip)
        const star = all.filter(v => v.tooltipText === "Pin to bar")[1]
        star.clicked()
        equal("star changes bar", panel.barPercent, 44)
        equal("star changes provider", panel.barProvider.provider, "Codex")
        panel.openScreen("settings")
        return settings
    }

    function settings() {
        const all = items(panel)
        ok("Settings title", all.some(v => v.title === "Settings"))
        ok("no meters", !all.some(v => v.text === "38%"))
        const pins = all.filter(v => v.bordered && v.text === "Local")
        equal("one Local pin", pins.length, 1)
        const pin = pins[0]
        pin.parent.forceLayout()
        ok("last pin wraps and fits", pin.y > 0 && pin.x + pin.width <= pin.parent.width)
        ok("no Settings arrows", !button("Previous provider"))
        panel.openScreen("panel")
        panel.viewDetails(0)
        return details
    }

    function details() {
        const bar = panel.barText
        button("Previous provider").clicked()
        equal("previous wraps", panel.provider.provider, "Local")
        equal("previous keeps bar", panel.barText, bar)
        button("Next provider").clicked()
        equal("next wraps", panel.provider.provider, "Claude")
        panel.openScreen("history")
        ok("History arrows", button("Previous provider"))
        return unreadFavorite
    }

    function unreadFavorite() {
        const opened = []
        panel.bar = {vertical: false, foreground: "white", urgent: "red", fontFamily: "sans",
                     run: command => { opened.push(command); return true }}
        const all = node => [node].concat(...Array.from(node.children, all))
        const usage = all(panel).find(v => typeof v.parse === "function" && v.barProvider !== undefined)
        const data = JSON.parse(JSON.stringify(usage.snapshot))
        data.primary = "codex"
        data.rows = data.rows.filter(row => row.provider !== "Codex")
        usage.parse(JSON.stringify(data))
        equal("unread favorite owns the bar", panel.barProvider.id, "codex")
        const bar = items(panel).find(v => v.hasVisualContent !== undefined && v.text === panel.barText)
        bar.pressed(Qt.MiddleButton)
        bar.pressed(Qt.BackButton)
        equal("bar dashboard opens the favorite's", opened[0], "xdg-open \"https://platform.openai.com/usage\"")
        equal("bar status opens the favorite's", opened[1], "xdg-open \"https://status.openai.com\"")
        data.primary = null
        data.rows.push(Object.assign({}, data.rows[0], {provider: "opencode Go", id: "opencode", label: "opencode Go"}))
        usage.parse(JSON.stringify(data))
        usage.pendingOverview = true
        panel.openScreen("panel")
        return () => {
            const stars = items(panel).filter(v => v.tooltipText === "Pin to bar")
            equal("one star per row", stars.length, usage.rows.length)
            stars[stars.length - 1].clicked()
            equal("star pins by row id", usage.pendingPrimary || usage.savingPrimary, "opencode")
        }
    }
}
