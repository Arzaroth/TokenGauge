import QtQuick
import QtTest

Check {
    width: 480
    height: 720
    TestEvent { id: pointer }

    function moveTo(item) {
        ok("pointer delivered", pointer.mouseMove(item, item.width / 2, item.height / 2, 1, Qt.NoButton, Qt.NoModifier))
    }

    function items(node) {
        let list = [node]
        for (let child of node.children)
            if (child.visible) list = list.concat(items(child))
        return list
    }

    function snapshot(body) {
        const data = JSON.parse(body)
        data.enabled = ["claude", "codex", "grok", "antigravity", "local"]
        data.panel_options.overview = true
        data.highest_provider = "Claude"
        data.update = null
        data.errors = [{provider: "antigravity", display: "Antigravity not signed in - run agy"}]
        for (let row of data.rows) {
            row.icon_svg = null
            row.overview = [{label: "Weekly", value: "38%", fraction: .38, reset: "1d", tone: "good", marker: .5}]
        }
        Object.assign(data.rows[0].overview[0], {tone: "critical", value: "93%", fraction: .93})
        data.rows.push({provider: "Local", label: "Local", stale: false, updated: "", panel: [], can_launch: true, glyph: "L",
            overview: [{label: "Self-hosted tokens this month", value: "1.2K", tone: "normal", fraction: null, reset: ""}]})
        return data
    }

    function checkSummary(all) {
        ok("ordinary percentages hidden", all.some(v => v.text === "38%" && v.opacity === 0))
        ok("critical percentage visible", all.some(v => v.text === "93%" && v.opacity === 1))
        ok("one name in error", all.some(v => v.text === "Antigravity not signed in - run agy"))
        ok("Local token count", all.some(v => v.text === "1.2K"))
    }
}
