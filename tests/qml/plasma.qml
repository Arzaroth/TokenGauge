import QtQuick
import Harness
import "../../plasma/org.tokengauge.plasmoid/contents/ui" as Widget

// The Plasma applet's data layer, loaded in a plain QML runtime against a
// recorded panel. Plasma is the one that goes out through a data engine keyed
// by the whole command line, so what this covers on top of the Omarchy harness
// is the quoting - a shell command interpolated into a source name - and the
// long poll, which is the applet's answer to a toolkit with no file watcher.
Item {
    Check { id: check; name: "plasma" }
    Widget.Service { id: service; binary: "tokengauge-waybar"; refreshSecs: 600 }

    property string panelJson
    property var delayed
    property var overview
    Component.onCompleted: check.run("fixtures/panel.json", function (json) {
        panelJson = json
        return startChecks()
    })

    function startChecks() {
        // Before any answer, an empty snapshot rather than a missing one, so
        // every binding under it resolves instead of throwing.
        check.equal("an empty snapshot, not a null one", service.snapshot.rows.length, 0)
        check.equal("nothing has failed yet", service.lastError, "")
        check.equal("not updating", service.updating, false)

        // The applet parks on the change instead of only polling: QML in a
        // plasmoid has no file watcher, so the wait happens in the binary.
        var watch = Registry.find("--wait-change")
        check.ok("it started the long poll on its own", watch !== null)
        if (!watch) return
        check.ok("the wait is bounded", watch.commandLine.indexOf("--wait-timeout 300") !== -1)
        check.ok("and brings back the new state", watch.commandLine.indexOf("--json") !== -1)
        check.ok("the source is the one it recorded", watch.commandLine === service.watchSource)

        // What crossed the shell: one `sh -c` with everything quoted inside it.
        var line = watch.commandLine
        check.ok("it goes through a shell", line.indexOf("sh -c ") === 0)
        check.ok("with PATH repaired first", line.indexOf('export PATH=') !== -1)
        check.ok("the binary is named", line.indexOf("tokengauge-waybar") !== -1)
        check.ok("nothing unquoted broke out", line.indexOf("; rm ") === -1)

        watch.answer(panelJson, "", 0)
        var initial = Registry.running.find(p => !p.commandLine.includes("--wait-change"))
        if (initial) initial.answer(panelJson, "", 0)

        // The answer landed and the source was released, so the next arming is
        // not refused by the guard that stops two waits overlapping.
        check.equal("the snapshot landed", service.snapshot.rows.length, 2)
        check.equal("no error", service.lastError, "")
        check.equal("the watch slot is free again", service.watchSource, "")
        check.equal("a success does not back off", service.watchFailures, 0)

        // The panel is the core's, walked rather than rebuilt.
        var row = service.snapshot.rows[0]
        check.equal("limits lead", row.panel[0].id, "limits")
        check.equal("and are meters", row.panel[0].kind, "meters")
        check.equal("cost follows", row.panel[1].id, "cost")
        check.equal("the bar is resolved", row.bar.percent, 68)
        check.equal("with its tier", row.bar.tone, "warn")
        check.equal("the hover summary is the core's", row.bar_tooltip.title, "Claude")

        // Several credentials are still one provider: one row, a group per
        // credential in its panel, told apart by `group`, the active one first.
        var grouped = null
        for (var r = 0; r < service.snapshot.rows.length; r++)
            if (String(service.snapshot.rows[r].provider).toLowerCase() === "codex") grouped = service.snapshot.rows[r]
        check.ok("the fixture carries a provider with several credentials", grouped !== null)
        if (grouped) {
            var groups = grouped.panel.filter(function (s) { return s.id === "limits" })
            check.ok("one group per credential", groups.length > 1)
            check.ok("each names its credential", groups.every(function (s) { return !!s.group }))
            check.ok("the active one leads", groups[0].title.indexOf("active") !== -1)
        }
        check.equal("the theme came along", service.snapshot.theme.red, "#f38ba8")

        // remuda's button follows the snapshot, and opening it is the binary's.
        check.equal("the recording serves no remuda", service.remudaServing, false)
        Registry.clear()
        service.addRemudaAccount()
        check.ok("adding an account ran the binary", Registry.find("--open=remuda-add") !== null)
        if (Registry.find("--open=remuda-add"))
            Registry.find("--open=remuda-add").answer(panelJson, "", 0)
        var serving = JSON.parse(panelJson)
        serving.remuda = { serving: true, version: "0.5.0" }
        Registry.clear()
        service.openRemuda()
        var remuda = Registry.find("--open=remuda")
        check.ok("opening remuda ran the binary", remuda !== null)
        if (remuda) {
            check.ok("and read the snapshot behind it",
                     remuda.commandLine.indexOf("--json") > remuda.commandLine.indexOf("--open=remuda"))
            remuda.answer(JSON.stringify(serving), "", 0)
            check.equal("a serving remuda shows the button", service.remudaServing, true)
        }

        // An action runs the flag and the read in one source, so the applet
        // never renders against pre-action state.
        Registry.clear()
        service.live = true
        var opened = Registry.find("--panel-opened")
        check.ok("opening the panel asks for current figures", opened !== null)
        if (opened) {
            check.ok("and nothing it prints reaches the parser",
                     opened.commandLine.indexOf("--panel-opened >/dev/null 2>&1;") !== -1)
            opened.answer(panelJson, "", 0)
        }
        service.live = false
        delayed = Registry.running.find(p => !p.commandLine.includes("--panel-opened"))

        Registry.clear()
        service.setPrimary("codex")
        var pinned = Registry.find("--set-primary")
        check.ok("repinning ran a command", pinned !== null)
        if (pinned) {
            check.ok("the read is chained behind it",
                     pinned.commandLine.indexOf("--json") > pinned.commandLine.indexOf("--set-primary"))
            var codex = JSON.parse(panelJson)
            codex.primary = "codex"
            pinned.answer(JSON.stringify(codex), "", 0)
            check.equal("details can select Claude", service.providerIndex("Claude", service.pinnedIndex), 0)
            check.equal("the bar still follows Codex", service.pinnedIndex, 1)
        }

        // The recording carries the binary's defaults.
        Registry.clear()
        service.launch("Codex")
        var launch = Registry.find("--launch")
        check.ok("start the row's CLI", launch && launch.commandLine.indexOf("Codex") !== -1)
        if (launch) launch.answer(panelJson, "", 0)
        check.equal("legacy snapshot opens details", service.panelOptions.overview, false)
        check.equal("split bars default on", service.panelOptions.split_bars, true)
        check.equal("weighted by default", service.panelOptions.plans_total, "weighted")
        Registry.clear()
        service.setPanel("overview", "true")
        check.equal("switch before the command answers", service.panelOptions.overview, true)
        var save = Registry.find("overview=true")
        check.ok("saving overview in the background", save !== null)
        overview = JSON.parse(panelJson)
        overview.panel_options.overview = true
        service.setPanel("overview", "false")
        check.equal("switch back while saving", service.panelOptions.overview, false)
        check.equal("only one save in flight", Registry.find("overview=false"), null)
        save.answer(JSON.stringify(overview), "", 0)
        check.equal("the first reply cannot switch views", service.panelOptions.overview, false)
        return confirmQueuedView
    }

    function confirmQueuedView() {
        Registry.find("overview=false").answer(panelJson, "", 0)
        check.equal("latest choice saved", service.pendingOverview, null)
        if (delayed) delayed.answer(JSON.stringify(overview), "", 0)
        check.equal("a delayed refresh cannot undo a write", service.panelOptions.overview, false)
        Registry.clear()
        service.setPanel("overview", "true")
        service.setPanel("overview", "false")
        Registry.find("overview=true").answer("", "snapshot failed", 1)
        return confirmRetry
    }

    function confirmRetry() {
        var restore = Registry.find("overview=false")
        check.ok("write the queued choice even if the previous snapshot failed", restore !== null)
        if (restore) restore.answer(panelJson, "", 0)
        check.equal("queued choice settles", service.pendingOverview, null)
        Registry.clear()
        service.setPanel("overview", "true")
        Registry.find("overview=true").answer("", "read-only", 1)
        check.equal("failed writes restore the saved view", service.panelOptions.overview, false)
        check.ok("failed writes report an error", service.lastError !== "")
        Registry.clear()
        service.setPanel("split_bars", "false")
        var option = Registry.find("--set-panel")
        check.ok("a panel option ran a command", option !== null)
        if (option) {
            check.ok("the option is quoted", option.commandLine.indexOf("split_bars=false") !== -1)
            check.ok("and the read is chained behind it",
                     option.commandLine.indexOf("--json") > option.commandLine.indexOf("--set-panel"))
            var flipped = JSON.parse(panelJson)
            flipped.panel_options = { overview: true, active_credential_only: true, plans_total: "absolute", split_bars: false }
            option.answer(JSON.stringify(flipped), "", 0)
            check.equal("overview selected", service.panelOptions.overview, true)
            check.equal("the switch reads the new state", service.panelOptions.split_bars, false)
            check.equal("and the total its mode", service.panelOptions.plans_total, "absolute")
        }

        // Only the update's own completion clears the flag. A refresh landing
        // mid-update used to put the button back to "Update" while the download
        // was still running.
        Registry.clear()
        service.applyUpdate()
        check.equal("the button is armed", service.updating, true)
        var refresh = Registry.find("--json")
        check.ok("the update command was run", refresh !== null)
        service.reload()
        var plain = Registry.find("--json")
        check.ok("the unrelated refresh ran", plain !== null)
        if (plain && plain.commandLine !== service.updateSource) {
            plain.answer(panelJson, "", 0)
            check.equal("an unrelated refresh does not disarm it", service.updating, true)
        }
        var mine = Registry.find("--update")
        check.ok("the update command is on the registry", mine !== null)
        if (mine) {
            mine.answer(panelJson, "", 0)
            check.equal("its own completion does", service.updating, false)
        }

        // A wait that fails instead of waiting - no binary on PATH, say - backs
        // off rather than respawning every 200ms forever.
        Registry.clear()
        service.watch()
        var failing = Registry.find("--wait-change")
        check.ok("the wait re-armed", failing !== null)
        if (failing) {
            failing.answer("", "no such file", 127)
            check.equal("a failed wait is counted", service.watchFailures, 1)
            check.equal("and reported", service.lastError, "no such file")
        }

        // Output that is not a snapshot is reported, not drawn.
        Registry.clear()
        service.reload()
        var broken = Registry.find("--json")
        check.ok("the reload ran", broken !== null)
        if (broken) {
            broken.answer("not json at all", "", 0)
            check.ok("unreadable output is reported", service.lastError.indexOf("parse error") === 0)
            check.equal("and the last good snapshot stays", service.snapshot.rows.length, 2)
        }

        Registry.clear()
        service.setPanel("overview", "true")
        Registry.find("overview=true").answer("bad json", "", 0)
        check.equal("a successful write survives bad JSON", service.panelOptions.overview, true)
        service.setPrimary("codex")
        service.setPrimary("claude")
        check.equal("one pin write at a time", Registry.find("claude"), null)
        Registry.find("--set-primary").answer(panelJson, "", 0)
        check.equal("stale view ignored", service.panelOptions.overview, true)
        check.equal("latest pin stays visible", service.primary, "claude")
        return confirmPin
    }

    function confirmPin() {
        var last = Registry.find("claude")
        check.ok("the second pin ran", last !== null)
        if (last) last.answer(JSON.stringify(overview), "", 0)
        check.equal("view reconciled", service.savedOverview, null)
        check.equal("pin reconciled", service.savedPrimary, "")
        var snapshot = JSON.parse(panelJson)
        snapshot.rows.reverse()
        snapshot.primary = null
        snapshot.highest_provider = "Claude"
        service.snapshot = snapshot
        check.equal("unpinning follows highest usage after reordering", service.pinnedIndex, 1)
        snapshot.primary = "grok"
        service.snapshot = JSON.parse(JSON.stringify(snapshot))
        check.equal("a disabled favorite falls back to highest", service.pinnedIndex, 1)
        snapshot.enabled.push("grok")
        service.snapshot = JSON.parse(JSON.stringify(snapshot))
        check.equal("an unavailable favorite does not borrow a percentage", service.pinnedIndex, -1)
        snapshot.primary = "codex"
        service.snapshot = JSON.parse(JSON.stringify(snapshot))
        check.equal("a favorite takes priority over highest usage", service.pinnedIndex, 0)
        snapshot.enabled.push("opencode")
        snapshot.rows.push({provider: "opencode Go", id: "opencode", label: "opencode Go", bar: {percent: 42}})
        snapshot.primary = "opencode"
        service.snapshot = JSON.parse(JSON.stringify(snapshot))
        check.equal("a favorite matches its row by id, not label", service.pinnedIndex, 2)
    }
}
