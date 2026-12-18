import QtQuick
import Harness
import "../../omarchy/arzaroth.tokengauge" as Widget

// The Omarchy widget's data layer, loaded in a plain QML runtime against a
// recorded panel. Nothing is spawned and nothing is drawn: what this covers is
// the half a syntax check cannot reach - the bindings, what the widget reads
// back out of the snapshot, and what it hands the binary on the next call.
Item {
    Check { id: check; name: "omarchy" }
    Widget.Usage { id: usage }

    property string panelJson
    property var recorded
    property var overview
    Component.onCompleted: check.run("fixtures/panel.json", function (json) {
        panelJson = json
        return startChecks()
    })

    function startChecks() {
        // Before any answer, no snapshot and no rows - the widget draws its
        // empty state rather than indexing into nothing.
        check.equal("no snapshot yet", usage.snapshot, null)
        check.equal("no rows yet", usage.rows.length, 0)
        check.equal("no bar provider yet", usage.barProvider, null)
        check.equal("nothing has failed yet", usage.lastError, "")

        var asked = Registry.find("--json")
        check.ok("the widget asked for a snapshot on its own", asked !== null)
        if (!asked) return

        // What crossed the process boundary: one `sh -c` that puts the user
        // bin dirs on PATH first, because uwsm hands the shell a PATH that
        // often lacks the directory the installer wrote the binary into.
        check.equal("it goes through a shell", asked.command[0], "sh")
        check.equal("as one command", asked.command[1], "-c")
        var line = asked.command[2]
        check.ok("PATH is repaired first", line.indexOf('export PATH="$HOME/.local/bin') === 0)
        check.ok("the binary is named", line.indexOf("tokengauge-waybar") !== -1)
        check.ok("and asked for JSON", line.indexOf("--json") !== -1)
        check.ok("no provider endpoint is named here", line.indexOf("http") === -1)

        asked.answer(panelJson, "", 0)

        // The answer arrived and every derived property followed it.
        // Against the recording rather than literals, for the same reason the
        // version is: adding a provider moved `allProviders` from 5 to 6 and
        // turned this suite red over a number no reader of it can act on.
        recorded = JSON.parse(panelJson)
        check.equal("the snapshot landed", usage.rows.length, recorded.rows.length)
        check.equal("the first row is the pinned one", usage.primary, recorded.primary)
        check.equal("the provider list is the full one",
                    usage.allProviders.length, recorded.providers.length)
        check.equal("enabled is the subset",
                    usage.enabledProviders.length, recorded.enabled.length)
        check.ok("and enabled really is a subset",
                 usage.enabledProviders.length < usage.allProviders.length)
        check.equal("no errors", usage.errors.length, 0)
        check.equal("loading cleared", usage.loading, false)
        check.equal("the revision counter moved", usage.revision, 1)
        // Against the recording rather than a literal: pinning the number here
        // makes every release edit a test, and a release that forgets turns a
        // green suite red for no reason anyone can act on.
        check.equal("the version came off the snapshot", usage.version, recorded.version)
        check.ok("and it is a version", /^[0-9]+\.[0-9]+\.[0-9]+/.test(usage.version))
        check.ok("the update banner has something to draw", usage.updateStatus.available)

        // The panel is the core's, walked rather than rebuilt. A widget that
        // decided its own section order would pass a syntax check and draw the
        // wrong thing.
        var row = usage.rows[0]
        check.equal("the row carries a resolved panel", row.panel.length, 2)
        check.equal("limits lead", row.panel[0].id, "limits")
        check.equal("and are meters", row.panel[0].kind, "meters")
        check.equal("cost follows", row.panel[1].id, "cost")
        check.equal("as rows", row.panel[1].kind, "rows")
        check.equal("the bar is resolved too", row.bar.percent, 68)
        check.equal("with its tier", row.bar.tone, "warn")
        check.ok("and the hover summary", row.bar_tooltip.lines.length === 3)

        // Several credentials are still one provider: one row, a group per
        // credential in its panel, told apart by `group`, the active one first.
        var grouped = null
        for (var r = 0; r < usage.rows.length; r++)
            if (String(usage.rows[r].provider).toLowerCase() === "codex") grouped = usage.rows[r]
        check.ok("the fixture carries a provider with several credentials", grouped !== null)
        if (grouped) {
            var groups = grouped.panel.filter(function (s) { return s.id === "limits" })
            check.ok("one group per credential", groups.length > 1)
            check.ok("each names its credential", groups.every(function (s) { return !!s.group }))
            check.ok("the active one leads", groups[0].title.indexOf("active") !== -1)
        }

        // The second screen. A machine with no store yet says so rather than
        // drawing an empty chart, which is the state every user starts in.
        check.equal("three ranges", row.history.series.length, 3)
        check.equal("the widest is a year", row.history.series[2].id, "12m")
        check.equal("and it knows it is empty", row.history.series[2].empty, true)

        // The widget's own version, read from the manifest beside it. The
        // plugin and the binary install separately, so reporting only one of
        // them is what makes a skew invisible.
        check.ok("the widget read its own version", usage.widgetVersion.length > 0)

        // An action runs the flag and the read in one subprocess, so the panel
        // never renders against pre-action state.
        check.ok("a word with no table reads in English", usage.t("Settings") === "Settings")

        Registry.clear()
        usage.live = true
        var opened = Registry.find("--panel-opened")
        check.ok("opening the panel asks for current figures", opened !== null)
        if (opened) {
            check.ok("and nothing it prints reaches the parser",
                     opened.command[2].indexOf("--panel-opened >/dev/null 2>&1;") !== -1)
            opened.answer(panelJson, "", 0)
        }
        usage.live = false

        Registry.clear()
        usage.setPrimary("codex")
        var pinned = Registry.find("--set-primary")
        check.ok("repinning ran a command", pinned !== null)
        if (pinned) {
            var pin = pinned.command[2]
            check.ok("the name is quoted", pin.indexOf("'codex'") !== -1)
            check.ok("and the read is chained behind it", pin.indexOf("&& ") !== -1)
            check.ok("in the same subprocess", pin.indexOf("--json") > pin.indexOf("--set-primary"))
            pinned.answer(panelJson, "", 0)
        }

        Registry.clear()
        usage.launch("Codex")
        var launch = Registry.find("--launch")
        check.ok("start the row's CLI", launch && launch.command[2].indexOf("Codex") !== -1)
        if (launch) launch.answer(panelJson, "", 0)
        check.equal("legacy snapshot opens details", usage.panelOptions.overview, false)
        check.equal("split bars default on", usage.panelOptions.split_bars, true)
        Registry.clear()
        usage.setPanel("overview", "true")
        check.equal("switch before the command answers", usage.panelOptions.overview, true)
        var save = Registry.find("overview=true")
        check.ok("saving overview in the background", save !== null)
        overview = JSON.parse(panelJson)
        overview.panel_options.overview = true
        usage.setPanel("overview", "false")
        check.equal("switch back while saving", usage.panelOptions.overview, false)
        check.equal("only one save in flight", Registry.find("overview=false"), null)
        save.answer(JSON.stringify(overview), "", 0)
        check.equal("the first reply cannot switch views", usage.panelOptions.overview, false)
        return confirmQueuedView
    }

    function confirmQueuedView() {
        Registry.find("overview=false").answer(panelJson, "", 0)
        check.equal("latest choice saved", usage.pendingOverview, null)
        Registry.clear()
        usage.setPanel("overview", "true")
        usage.setPanel("overview", "false")
        Registry.find("overview=true").answer("", "snapshot failed", 1)
        return confirmRetry
    }

    function confirmRetry() {
        var restore = Registry.find("overview=false")
        check.ok("write the queued choice even if the previous snapshot failed", restore !== null)
        if (restore) restore.answer(panelJson, "", 0)
        check.equal("queued choice settles", usage.pendingOverview, null)
        Registry.clear()
        usage.setPanel("overview", "true")
        Registry.find("overview=true").answer("", "read-only", 1)
        check.equal("failed writes restore the saved view", usage.panelOptions.overview, false)
        check.ok("failed writes report an error", usage.lastError !== "")
        Registry.clear()
        usage.reload()
        var refresh = Registry.find("--json")
        usage.setPanel("overview", "true")
        check.equal("a busy snapshot cannot block a switch", usage.panelOptions.overview, true)
        check.equal("no concurrent write", Registry.find("overview=true"), null)
        refresh.answer(panelJson, "", 0)
        return queuePin
    }

    function queuePin() {
        usage.setPrimary("codex")
        check.equal("queue pin during save", Registry.find("--set-primary"), null)
        usage.launch("Claude")
        var start = Registry.find("--launch")
        check.ok("can launch during a view write", start !== null)
        start.answer("", "", 0)
        Registry.find("overview=true").answer(JSON.stringify(overview), "", 0)
        check.equal("queued choice confirmed", usage.panelOptions.overview, true)
        return confirmPin
    }

    function confirmPin() {
        var pinAfterSave = Registry.find("--set-primary")
        check.ok("pin runs after the view save", pinAfterSave !== null)
        if (pinAfterSave) pinAfterSave.answer(JSON.stringify(overview), "", 0)
        Registry.clear()
        usage.setPanel("plans_total", "absolute")
        var option = Registry.find("--set-panel")
        check.ok("a panel option ran a command", option !== null)
        if (option) {
            var line = option.command[2]
            check.ok("the option is quoted", line.indexOf("'plans_total=absolute'") !== -1)
            check.ok("and the read is chained behind it", line.indexOf("--json") > line.indexOf("--set-panel"))
            var flipped = JSON.parse(panelJson)
            flipped.panel_options = { overview: true, active_credential_only: false, plans_total: "absolute", split_bars: true }
            option.answer(JSON.stringify(flipped), "", 0)
            check.equal("overview selected", usage.panelOptions.overview, true)
            check.equal("the switch reads the new state", usage.panelOptions.plans_total, "absolute")
        }

        Registry.clear()
        usage.addRemudaAccount()
        check.ok("adding an account ran the binary", Registry.find("--open=remuda-add") !== null)
        if (Registry.find("--open=remuda-add"))
            Registry.find("--open=remuda-add").answer(panelJson, "", 0)

        // remuda's button follows the snapshot, and opening it is the binary's.
        check.equal("the recording serves no remuda", usage.remudaServing, false)
        Registry.clear()
        usage.openRemuda()
        var remuda = Registry.find("--open=remuda")
        check.ok("opening remuda ran the binary", remuda !== null)
        if (remuda) {
            var serving = JSON.parse(panelJson)
            serving.remuda = { serving: true, version: "0.5.0" }
            check.ok("and read the snapshot behind it",
                     remuda.command[2].indexOf("--json") > remuda.command[2].indexOf("--open=remuda"))
            remuda.answer(JSON.stringify(serving), "", 0)
            check.equal("a serving remuda shows the button", usage.remudaServing, true)
        }

        // A run already in flight is refused rather than queued, so a button
        // that arms a spinner is told the request never started.
        Registry.clear()
        check.equal("the first run is accepted", usage.run("true"), true)
        check.equal("the second is refused", usage.run("true"), false)
        var inflight = Registry.find("true")
        if (inflight) inflight.answer(panelJson, "", 0)

        // Output that is not a snapshot is reported, not drawn.
        Registry.clear()
        usage.reload()
        var broken = Registry.find("--json")
        check.ok("the reload ran", broken !== null)
        if (broken) {
            broken.answer("not json at all", "", 0)
            check.equal("unreadable output is reported", usage.lastError, "Unreadable snapshot")
            check.equal("and the last good snapshot stays",
                        usage.rows.length, recorded.rows.length)
        }

        Registry.clear()
        usage.setPrimary("codex")
        check.equal("pin selected immediately", usage.primary, "codex")
        check.equal("the bar follows the pin", usage.barProvider.provider, "Codex")
        usage.setPrimary("highest")
        check.equal("a second click unpins immediately", usage.primary, "")
        check.equal("unpinning restores highest usage", usage.barProvider.provider, "Claude")
        usage.setPanel("language", "en")
        usage.setPanel("language", "fr")
        Registry.find("--set-primary").answer(panelJson, "", 0)
        check.equal("old pin reply cannot undo a second click", usage.primary, "")
        return confirmUnpin
    }

    function confirmUnpin() {
        Registry.find("highest").answer(panelJson, "", 0)
        return confirmLanguage
    }

    function confirmLanguage() {
        var last = Registry.find("language=fr")
        check.ok("last queued language ran", last !== null)
        if (last) last.answer(panelJson, "", 0)
        var snapshot = JSON.parse(panelJson)
        snapshot.primary = null
        snapshot.highest_provider = "Claude"
        snapshot.rows.reverse()
        snapshot.rows.unshift({ provider: "Local", bar: { percent: null } })
        usage.parse(JSON.stringify(snapshot))
        check.equal("highest usage ignores row order and missing quotas", usage.barProvider.provider, "Claude")
        snapshot.primary = "grok"
        usage.parse(JSON.stringify(snapshot))
        check.equal("a disabled favorite falls back to highest", usage.barProvider.provider, "Claude")
        snapshot.enabled.push("grok")
        usage.parse(JSON.stringify(snapshot))
        check.ok("an unavailable favorite does not borrow a percentage", !usage.barProvider?.bar?.percent)
        snapshot.primary = "local"
        usage.parse(JSON.stringify(snapshot))
        check.equal("a favorite without a quota still owns the bar", usage.barProvider.provider, "Local")
        snapshot.enabled.push("opencode")
        snapshot.rows.push({provider: "opencode Go", id: "opencode", label: "opencode Go", bar: {percent: 42}})
        snapshot.primary = "opencode"
        usage.parse(JSON.stringify(snapshot))
        check.equal("a favorite matches its row by id, not label", usage.barProvider?.bar?.percent, 42)
    }
}
