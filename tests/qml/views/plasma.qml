import QtQuick
import Harness
import "Plasma"

PanelCheck {
    name: "Plasma panel"
    Widget { id: panel; width: 440; height: 600 }

    function button(name) { return items(panel).find(v => v.text === name && v.clicked) }

    Component.onCompleted: run("panel.json", body => {
        if (Qt.application.arguments.includes("recorded"))
            return recorded(body, panel,
                data => { panel.service.snapshot = data },
                () => items(panel).find(v => v.clicked && v.text?.startsWith("Codex")).clicked(),
                () => button("Previous provider").clicked(),
                () => panel.selectedProviderId, () => panel.selRow.provider)
        const data = snapshot(body)
        const empty = Object.assign({}, data, {rows: [], highest_provider: null, primary: "Codex", enabled: []})
        panel.service.snapshot = empty
        equal("disabled favorite has no icon", panel.selRow, null)
        equal("empty panel title", panel.toolTipMainText, "TokenGauge")
        panel.service.snapshot = Object.assign({}, empty, {enabled: ["codex"]})
        equal("uncached favorite keeps its icon", panel.selRow.id, "codex")
        equal("uncached favorite title", panel.toolTipMainText, "Codex")
        panel.service.snapshot = data
        return overview
    })

    function overview() {
        const all = items(panel)
        ok("Overview title", all.some(v => v.text === "Overview"))
        checkSummary(all)
        const value = all.find(v => v.text === "38%")
        moveTo(value)
        equal("hover reveals usage", value.opacity, 1)
        equal("hover keeps bar", panel.selRow.provider, "Claude")
        moveTo(all.find(v => v.text === "Overview"))
        equal("leaving hides usage", value.opacity, 0)
        button("Start session · Local").clicked()
        const launch = Registry.find("--launch")
        ok("Local start command", launch?.commandLine.includes("Local"))
        const star = all.filter(v => v.text === "Pin to bar" && v.clicked)[1]
        star.clicked()
        equal("star changes bar", panel.selRow.provider, "Codex")
        star.clicked()
        equal("unpin restores highest", panel.selRow.provider, "Claude")
        button("Details").clicked()
        return details
    }

    function details() {
        button("Previous provider").clicked()
        equal("previous wraps", panel.selectedProviderId, "Local")
        equal("previous keeps bar", panel.selRow.provider, "Claude")
        button("Next provider").clicked()
        equal("next wraps", panel.selectedProviderId, "Claude")
        button("History").clicked()
        ok("History arrows", button("Next provider"))
        button("Settings").clicked()
        return settings
    }

    function settings() {
        const all = items(panel)
        ok("no Settings arrows", !button("Next provider"))
        ok("Local hint", all.some(v => v.text?.startsWith("Local counts tokens")))
        equal("Local enable and pin controls", all.filter(v => v.text === "Local" && v.clicked).length, 2)
        const data = JSON.parse(JSON.stringify(panel.service.snapshot))
        data.primary = null
        data.rows.push(Object.assign({}, data.rows[0], {provider: "opencode Go", id: "opencode", label: "opencode Go"}))
        panel.service.snapshot = data
        panel.service.pendingOverview = true
        button("Settings").clicked()
        return opencodeStar
    }

    function opencodeStar() {
        const stars = items(panel).filter(v => v.text === "Pin to bar" && v.clicked)
        equal("one star per row", stars.length, panel.service.snapshot.rows.length)
        stars[stars.length - 1].clicked()
        equal("star pins by row id", panel.service.pendingPrimary || panel.service.savingPrimary, "opencode")
    }
}
