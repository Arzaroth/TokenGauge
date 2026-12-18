import QtQuick
import Quickshell
import Quickshell.Io

// The data side of the widget. Everything the panel draws comes from one
// `tokengauge-waybar --json` snapshot; the QML never reads a credential, a
// cache file, or a provider endpoint itself.
Item {
  id: root
  visible: false

  property var settings: ({})

  // Set by the panel while it is open; see the tick timer at the foot.
  property bool live: false
  // `;`, not `&&`: a binary older than this widget refuses the flag, and the panel
  // still has to read the snapshot.
  onLiveChanged: if (live) run(shellQuote(binary) + " --panel-opened >/dev/null 2>&1; " + shellQuote(binary) + " --json")

  property var snapshot: null
  property string lastError: ""
  property bool loading: false
  property bool updating: false
  property int revision: 0

  readonly property string binary: String(setting("binary", "tokengauge-waybar"))
  readonly property int refreshIntervalSec: Math.max(30, Number(setting("refreshIntervalSec", 600)) || 600)

  readonly property var rows: snapshot && Array.isArray(snapshot.rows) ? snapshot.rows : []
  readonly property var errors: snapshot && Array.isArray(snapshot.errors) ? snapshot.errors : []
  // Not `enabled`: that is a property every Item already has, and shadowing it
  // makes the engine warn and leaves the widget with no way to be disabled.
  readonly property var enabledProviders: snapshot && Array.isArray(snapshot.enabled) ? snapshot.enabled : []
  // Every toggleable provider, not just the enabled ones - the settings pane
  // needs the full list to draw a switch for each.
  readonly property var allProviders: snapshot && Array.isArray(snapshot.providers) ? snapshot.providers : []
  readonly property var providerCatalog: snapshot && Array.isArray(snapshot.provider_catalog) ? snapshot.provider_catalog : []
  readonly property string primary: {
    var name = pendingPrimary || savingPrimary || savedPrimary || (snapshot && snapshot.primary) || ""
    return name === "highest" ? "" : name
  }

  function rowId(row) {
    return String(row.id || row.provider).toLowerCase()
  }

  readonly property var barProvider: {
    var pin = primary.toLowerCase()
    var match = rows.find(row => rowId(row) === pin)
    if (match) return match
    if (pin && enabledProviders.indexOf(pin) >= 0)
      return providerCatalog.find(entry => entry.id === pin) || null
    var highest = String(snapshot?.highest_provider || "").toLowerCase()
    return rows.find(row => String(row.provider).toLowerCase() === highest) || rows[0] || null
  }

  // An older binary carries no `panel_options`; its panel is drawn with the
  // defaults, so that is what the switches show.
  property var pendingOverview: null
  property var savingOverview: null
  property string pendingPrimary: ""
  property string savingPrimary: ""
  property string savedPrimary: ""
  property var savedOverview: null
  property var pendingSettings: ({})
  readonly property var panelOptions: {
    var o = snapshot && snapshot.panel_options ? snapshot.panel_options : {}
    return {
      overview: pendingOverview !== null ? pendingOverview : savedOverview !== null ? savedOverview : o.overview === true,
      active_credential_only: o.active_credential_only === true,
      plans_total: o.plans_total === "absolute" ? "absolute" : "weighted",
      split_bars: o.split_bars !== false,
      language: o.language === "en" || o.language === "fr" ? o.language : "auto"
    }
  }
  readonly property var strings: snapshot && snapshot.strings ? snapshot.strings : ({})

  function t(english) {
    return strings[english] || english
  }

  readonly property string version: snapshot ? String(snapshot.version || "") : ""

  readonly property var updateStatus: snapshot ? snapshot.update : null

  // A few bytes the binary rewrites after every fetch. Watching it turns the
  // panel from polling into push: a fetch by the daemon, the TUI or another
  // frontend lands here at once instead of on the next timer tick. The
  // snapshot still only ever comes from `--json`.
  readonly property string revisionFile: snapshot ? String(snapshot.revision_file || "") : ""

  FileView {
    path: root.revisionFile
    watchChanges: root.revisionFile !== ""
    printErrors: false
    // One in-place rewrite raises more than one change; coalesce them into a
    // single re-read.
    onFileChanged: revisionSettle.restart()
  }

  Timer {
    id: revisionSettle
    interval: 250
    repeat: false
    // reload() refuses while a run is in flight, and the change that woke us is
    // not repeated; wait out the run rather than dropping the update until the
    // next poll.
    onTriggered: if (!root.reload()) restart()
  }

  // The widget's own version, read from the manifest sitting next to this file.
  // The plugin directory and the binary are installed separately, so the two
  // can drift; reporting only the binary's version hides exactly that.
  property string widgetVersion: ""

  FileView {
    path: Qt.resolvedUrl("manifest.json").toString().replace(/^file:\/\//, "")
    watchChanges: false
    printErrors: false
    onLoaded: {
      try {
        root.widgetVersion = String((JSON.parse(text()) || {}).version || "")
      } catch (e) {
        root.widgetVersion = ""
      }
    }
    onLoadFailed: root.widgetVersion = ""
  }

  function setting(name, fallback) {
    var value = settings ? settings[name] : undefined
    return value === undefined || value === null ? fallback : value
  }

  // uwsm hands the shell a PATH that often lacks ~/.local/bin, which is where
  // the installer drops the binaries. Same wrapper the Plasma applet uses.
  function shellQuote(s) {
    return "'" + String(s).replace(/'/g, "'\\''") + "'"
  }

  function command(tail) {
    return ["sh", "-c", 'export PATH="$HOME/.local/bin:$HOME/bin:/usr/local/bin:$PATH"; ' + tail]
  }

  // Returns false when a run is already in flight, so callers that arm a
  // spinner do not leave it spinning on a request that never started.
  function run(tail) {
    if (snapshotProcess.running) return false
    root.loading = true
    snapshotProcess.command = command(tail)
    snapshotProcess.running = true
    watchdog.restart()
    return true
  }

  // A run that never returns would pin `running` true and block every later
  // refresh for the life of the shell. SIGTERM first, because a wedged fetch
  // still gets to clean up; SIGKILL only if it ignores that.
  Timer {
    id: watchdog
    interval: 90000
    repeat: false
    onTriggered: {
      if (!snapshotProcess.running) return
      console.warn("tokengauge", "snapshot run timed out, terminating")
      root.lastError = "Snapshot timed out"
      snapshotProcess.running = false
      killTimer.restart()
    }
  }

  Timer {
    id: killTimer
    interval: 5000
    repeat: false
    onTriggered: if (snapshotProcess.running) snapshotProcess.signal(9)
  }

  function reload() {
    return run(shellQuote(binary) + " --json")
  }

  // Run an action flag, then re-read the snapshot in the same subprocess so
  // the panel never renders against pre-action state.
  function action(flag) {
    run(shellQuote(binary) + " " + flag + " && " + shellQuote(binary) + " --json")
  }

  function refreshNow() {
    action("--refresh")
  }

  readonly property bool remudaServing: !!(snapshot && snapshot.remuda && snapshot.remuda.serving)

  function openRemuda() {
    action("--open=remuda")
  }

  function addRemudaAccount() {
    action("--open=remuda-add")
  }

  // Both of these rewrite ~/.config/tokengauge/config.toml and reload the
  // daemon. `--set-provider` fetches a newly enabled provider before it
  // returns, so the --json chained behind it already carries the new row and
  // the chip that switches to it.
  function setProvider(name, enable) {
    action("--set-provider " + shellQuote(name + "=" + (enable ? "true" : "false")))
  }

  function setPrimary(name) {
    pendingPrimary = name.toLowerCase()
    savePending()
  }

  function savePending() {
    if (loading || snapshotProcess.running) return
    if (pendingOverview !== null) {
      saveOverview()
    } else if (pendingPrimary !== "") {
      savingPrimary = pendingPrimary
      pendingPrimary = ""
      savePreference("--set-primary " + shellQuote(savingPrimary))
    } else {
      var key = Object.keys(pendingSettings)[0]
      if (!key) return
      var value = pendingSettings[key]
      delete pendingSettings[key]
      action("--set-panel " + shellQuote(key + "=" + value))
    }
  }

  function savePreference(flag) {
    run(shellQuote(binary) + " " + flag + " && { " + shellQuote(binary) + " --json || :; }")
  }

  function launch(provider) {
    if (launcher.running) return
    launcher.command = command(shellQuote(binary) + " --launch=" + shellQuote(String(provider)))
    launcher.running = true
  }

  Process {
    id: launcher
    onExited: function(exitCode) {
      if (exitCode !== 0) root.lastError = "tokengauge-waybar exited " + exitCode
    }
  }

  function setPanel(key, value) {
    if (key === "overview") {
      pendingOverview = value === "true"
      saveOverview()
      return
    }
    pendingSettings[key] = value
    savePending()
  }

  function saveOverview() {
    if (pendingOverview === null || loading || snapshotProcess.running) return
    savingOverview = pendingOverview
    savePreference("--set-panel " + shellQuote("overview=" + savingOverview))
  }

  // `--sync-setup` returns as soon as it has spawned a terminal, so the
  // snapshot read chained behind it is not waiting on the user. `&&` and a kept
  // stderr, exactly as applyUpdate does it: with `;` the compound command exits
  // 0 whatever setup did, and "no terminal found" would be dropped along with
  // the exit status. Nothing needs refreshing after a failure anyway.
  function openSyncSetup() {
    run(shellQuote(binary) + " --sync-setup >/dev/null && "
        + shellQuote(binary) + " --json")
  }

  function applyUpdate() {
    // --update's human-readable stdout would break JSON.parse; its stderr is
    // kept so a failed update still surfaces. The flag is armed only once the
    // run is accepted, or a refused one strands the button on "Updating…".
    root.updating = run(shellQuote(binary) + " --update >/dev/null && "
                        + shellQuote(binary) + " --json")
  }

  Process {
    id: snapshotProcess
    running: false

    onExited: function(exitCode) {
      watchdog.stop()
      killTimer.stop()
      root.loading = false
      root.updating = false
      if (exitCode !== 0 && root.lastError === "")
        root.lastError = "tokengauge-waybar exited " + exitCode
      if (exitCode === 0 && root.savingOverview !== null)
        root.savedOverview = root.savingOverview
      if (exitCode === 0 && root.savingPrimary !== "")
        root.savedPrimary = root.savingPrimary
      root.reconcile()
      root.savingPrimary = ""
      if (root.savingOverview === root.pendingOverview) root.pendingOverview = null
      root.savingOverview = null
      if (root.pendingOverview !== null || root.pendingPrimary !== "" || Object.keys(root.pendingSettings).length) Qt.callLater(root.savePending)
    }

    stdout: StdioCollector {
      waitForEnd: true
      onStreamFinished: root.parse(text)
    }

    stderr: StdioCollector {
      waitForEnd: true
      onStreamFinished: {
        var message = String(text || "").trim()
        if (message !== "") console.warn("tokengauge", message)
      }
    }
  }

  function reconcile() {
    if (!snapshot) return
    if (snapshot.panel_options && snapshot.panel_options.overview === savedOverview) savedOverview = null
    if (String(snapshot.primary || "highest").toLowerCase() === savedPrimary) savedPrimary = ""
  }

  function parse(text) {
    var raw = String(text || "").trim()
    if (raw === "") return
    try {
      var parsed = JSON.parse(raw)
      if (parsed && typeof parsed === "object") {
        root.snapshot = parsed
        root.reconcile()
        root.lastError = ""
        root.revision++
      }
    } catch (e) {
      root.lastError = "Unreadable snapshot"
      console.warn("tokengauge", "Ignoring bad snapshot", e)
    }
  }

  Timer {
    interval: root.refreshIntervalSec * 1000
    running: true
    repeat: true
    onTriggered: root.reload()
  }

  // The panel is on screen. Reset times are relative to the clock at render
  // time, not to the fetch, so re-running `--json` is what makes the countdown
  // tick - and it is cheap: the binary serves the snapshot it already has and
  // only refetches once that snapshot has aged past `refresh_secs`.
  Timer {
    interval: 30000
    running: root.live
    repeat: true
    onTriggered: root.reload()
  }

  Component.onCompleted: reload()
}
