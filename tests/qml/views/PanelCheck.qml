import QtQuick
import QtTest

Check {
    id: harness
    width: 480
    height: 720
    TestEvent { id: pointer }
    TestResult { id: renderer }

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

    function delegates(parent) {
        return Array.from(parent.children).filter(v => v.visible && v.modelData?.label !== undefined)
    }

    function checkLogo(header, row, shot) {
        const url = "file://" + row.icon_svg
        // Plasma paints an IconImage. Quickshell masks a coloured rectangle
        // with a hidden Image, so its BrandMark must be sampled as a whole.
        const mark = header.find(v => v.source?.toString() === url ||
            (v.entry?.id === row.id && v.ink !== undefined && Array.from(v.children).some(image =>
                image.source?.toString() === url && image.status === Image.Ready)))
        ok(row.label + " logo bounds", mark && mark.width > 0 && mark.height > 0)
        if (!mark) return

        // Sample the composited window, accounting for the device pixel ratio.
        // Each fixture fills a different half, with a transparent top edge.
        const pixel = (x, y) => {
            const point = mark.mapToItem(harness, x * mark.width, y * mark.height)
            return shot.pixel(Math.floor(point.x * shot.width / harness.width),
                              Math.floor(point.y * shot.height / harness.height))
        }
        const ink = row.id === "claude" ? 0.25 : 0.75
        const background = pixel(1 - ink, 0.5)
        ok(row.label + " painted logo", pixel(ink, 0.5) !== background && pixel(ink, 0.04) === background)
    }

    function checkDetails(panel, row) {
        const sections = items(panel).filter(v => v.modelData?.rows !== undefined)
        equal(row.label + " sections", sections.length, row.panel.length)
        for (const [i, section] of row.panel.entries()) {
            const view = sections[i]
            ok("section " + i + " " + section.title, items(view).some(v => v.text === section.title))
            const lines = delegates(view)
            equal(section.title + " rows", lines.length, section.rows.length)
            for (const [j, line] of section.rows.entries()) {
                const text = items(lines[j]).filter(v => v.opacity > 0).map(v => v.text)
                const where = row.label + " " + section.title + " " + line.label
                ok(where + " label", text.includes(line.label))
                if (section.kind === "bars" && line.suffix) {
                    ok(where + " value and suffix", text.includes(line.value + "  ·  " + line.suffix))
                } else {
                    ok(where + " value", text.includes(line.value))
                    if (line.suffix) ok(where + " suffix", text.includes(line.suffix))
                }
            }
        }
    }

    function recorded(body, panel, show, choose, previous, current, pinned) {
        const sample = JSON.parse(body)
        sample.panel_options.overview = true
        for (const row of sample.rows)
            row.icon_svg = Qt.resolvedUrl(row.id + ".svg").toString().slice(7)
        show(sample)
        return () => {
            renderer.waitForRendering(panel, 1000)
            const shot = renderer.grabImage(harness)
            const all = items(panel)
            for (const row of sample.rows) {
                const summary = all.find(v => v.modelData?.id === row.id && v.modelData?.overview)
                const header = items(summary)
                ok(row.label + " header", header.some(v => v.text?.startsWith(row.label)))
                checkLogo(header, row, shot)
                const lines = delegates(summary)
                equal(row.label + " overview rows", lines.length, row.overview.length)
                for (const [i, line] of row.overview.entries()) {
                    const fields = items(lines[i])
                    const value = fields.find(v => v.text === line.value)
                    ok(row.label + " " + line.label, value && fields.some(v => v.text === line.label))
                    moveTo(value)
                    equal("reveal " + line.value, value.opacity, 1)
                }
            }
            choose()
            return () => {
                equal("chose second provider", current(), "Codex")
                equal("pin after choosing", pinned(), "Claude")
                checkDetails(panel, sample.rows[1])
                previous()
                return () => {
                    equal("previous provider", current(), "Claude")
                    equal("pin after browsing", pinned(), "Claude")
                    checkDetails(panel, sample.rows[0])
                }
            }
        }
    }
}
