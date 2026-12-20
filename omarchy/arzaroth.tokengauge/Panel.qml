import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import QtQuick.Effects
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import qs.Ui as Ui

Ui.Panel {
  id: root
  moduleName: "arzaroth.tokengauge"
  ipcTarget: "arzaroth.tokengauge"
  manageIpc: false

  // Ui.Panel does not lift these off the host the way Ui.BarWidget does, and
  // this file is the bar-widget entry point as well as the popup.
  readonly property bool vertical: bar ? bar.vertical : false

  readonly property color foreground: bar ? bar.foreground : Commons.Color.foreground
  readonly property color urgent: bar ? bar.urgent : Commons.Color.urgent
  readonly property color dim: Qt.darker(foreground, 1.55)
  readonly property color track: Style.selectedFillFor(foreground, Commons.Color.accent)
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family

  readonly property var providers: usage.rows
  // The selection follows the provider id, not the slot it sits in, so a row
  // that appears or drops out on a refresh cannot swap what you were reading.
  property string selectedProviderId: ""
  property string hoveredProviderId: ""
  readonly property int providerIndex: {
    var target = overview && !keyboardSelection && hoveredProviderId ? hoveredProviderId : selectedProviderId
    for (var i = 0; i < providers.length; i++)
      if (String(providers[i].provider) === target) return i
    return Math.max(0, providers.indexOf(usage.barProvider))
  }
  readonly property var provider: providers.length > 0 ? providers[providerIndex] : null

  // The panel layout comes from the core, already ordered and formatted, so
  // this file decides how a section looks and never what is in one.
  readonly property var sections: provider && Array.isArray(provider.panel) ? provider.panel : []
  property string preferredTokenTab: ""
  readonly property var tokenTabs: provider && Array.isArray(provider.token_tabs) ? provider.token_tabs : []
  readonly property int tokenIndex: Math.max(0, tokenTabs.findIndex(tab => tab.value === preferredTokenTab))
  readonly property var tokenTab: tokenTabs[tokenIndex] || null
  readonly property var barProvider: usage.barProvider
  readonly property var barPercent: barProvider?.bar?.percent ?? null
  readonly property bool alarming: barPercent != null && barPercent >= 90

  readonly property bool overview: showPanel && providers.length > 1 && usage.panelOptions.overview
  property bool keyboardSelection: false
  onOverviewChanged: {
    hoveredProviderId = ""
    keyboardSelection = false
    panelFlick.contentY = 0
  }

  function viewDetails(index) {
    selectProvider(index)
    usage.setPanel("overview", "false")
  }

  property bool settingsOpen: false
  property bool historyOpen: false
  // Which range the history screen is showing. Every range is already on the
  // row, so cycling one is a rebind rather than another `--json`.
  property int historyRange: 0

  // Settings and history are both second screens over the panel, and exactly
  // one of the three is up at a time. A year of bars does not belong above the
  // limit gauges, which is why history is a screen rather than a section.
  readonly property bool showPanel: !root.settingsOpen && !root.historyOpen

  function openScreen(which) {
    panelFlick.contentY = 0
    root.settingsOpen = which === "settings"
    root.historyOpen = which === "history"
  }

  readonly property var history: provider && provider.history ? provider.history : null
  readonly property var historySeries: history && Array.isArray(history.series)
                                       && history.series.length > 0
    ? history.series[Math.min(root.historyRange, history.series.length - 1)]
    : null
  property real wheelAccumulator: 0

  // The frontend's own read failure - a binary that vanished, a snapshot that
  // will not parse - which is the state that looks exactly like a working
  // panel because the last good numbers stay on screen.
  //
  // Per-provider fetch errors are not folded in here: the Errors repeater at
  // the foot of the panel already lists them, and joining them into this
  // banner printed every one of them twice.
  readonly property string errorText: present(usage.lastError)


  // Style.duration is 0 when animations are off; shells before 4.5 have none.
  function motion(ms) { return typeof Style.duration === "function" ? Style.duration(ms) : ms }
  function clamp(v, lo, hi) { return Math.max(lo, Math.min(hi, v)) }
  function alpha(c, a) { return Qt.rgba(c.r, c.g, c.b, a) }

  // The snapshot spells "no value" as an em dash, which reads as content to
  // every `!== ""` check downstream.
  function present(value) {
    var text = String(value === null || value === undefined ? "" : value).trim()
    return text === "" || text === "-" || text === "—" ? "" : text
  }

  function togglePanelOption(key) {
    var options = usage.panelOptions
    if (key === "plans_total")
      usage.setPanel(key, options.plans_total === "absolute" ? "weighted" : "absolute")
    else
      usage.setPanel(key, options[key] ? "false" : "true")
  }

  function cyclePin() {
    var choices = ["highest"].concat(usage.enabledProviders.map(function(id) { return String(id) }))
    var current = present(usage.primary) === "" ? "highest" : String(usage.primary).toLowerCase()
    var at = choices.indexOf(current)
    usage.setPrimary(choices[(at + 1) % choices.length])
  }

  // `tokengauge-waybar --open` resolves the provider from the config, not from
  // the caller, so it would open the pinned provider rather than the tab you
  // are looking at. The row carries its own URLs instead.
  function openProviderUrl(key, row = provider) {
    if (!row) return
    var url = present(row[key])
    if (url === "") return
    if (bar) bar.run("xdg-open " + JSON.stringify(url))
    else Quickshell.execDetached(["xdg-open", url])
  }

  function revealTokenTab() {
    for (var i = 0; i < detailSections.count; i++) {
      var item = detailSections.itemAt(i)
      if (item && item.tabbed && item.visible) {
        panelFlick.contentY = Math.min(item.y, Math.max(0, panelFlick.contentHeight - panelFlick.height))
        return
      }
    }
  }

  function selectHistoryRange(index) {
    var series = root.history && Array.isArray(root.history.series) ? root.history.series : []
    if (index >= 0 && index < series.length)
      root.historyRange = index
  }

  function selectProvider(index) {
    if (providers.length === 0) return
    var wrapped = ((index % providers.length) + providers.length) % providers.length
    selectedProviderId = String(providers[wrapped].provider)
  }

  // ------------------------------------------------------------ sections

  // A tone name from the core mapped onto the bar's palette. Omarchy themes
  // carry a foreground and an urgent colour and nothing between them, so the
  // green/yellow tiers the other frontends draw collapse onto the foreground
  // here rather than inventing two colours the theme never picked.
  function toneColor(tone) {
    switch (String(tone)) {
      case "critical": return root.urgent
      case "dim": return root.dim
      default: return root.foreground
    }
  }

  function joinValue(row) {
    var value = present(row.value)
    var suffix = present(row.suffix)
    return suffix === "" ? value : value + "  \u00b7  " + suffix
  }

  // A disabled provider has no row to carry its display name, so the settings
  // pane falls back to the id - which needs the same acronym casing.
  function catalogEntry(id) {
    var key = String(id || "").toLowerCase()
    var list = usage.providerCatalog
    for (var i = 0; i < list.length; i++)
      if (String(list[i].id) === key) return list[i]
    return null
  }

  function providerLabel(id) {
    var key = String(id || "").toLowerCase()
    for (var i = 0; i < providers.length; i++) {
      var row = providers[i]
      if (String(row.provider).toLowerCase() === key) return String(row.label || row.provider)
    }
    var entry = catalogEntry(key)
    if (entry) return String(entry.label)
    if (/^(glm|gpt|zai|ai)$/i.test(key)) return key.toUpperCase()
    return key.charAt(0).toUpperCase() + key.slice(1)
  }

  // -------------------------------------------------------- brand marks

  readonly property color accentColor: provider && present(provider.color) !== ""
    ? provider.color : foreground
  // A black-and-white mark has no colour of its own and takes the theme's
  // foreground, which the file baked for a dark panel cannot. An older binary
  // sends no `mark_color` and tints with the accent, as it always did.
  readonly property color markColor: !provider ? foreground
    : provider.mark_color === undefined ? accentColor
    : present(provider.mark_color) !== "" ? provider.mark_color : foreground

  function markSource(row) {
    if (!row) return ""
    var path = root.present(row.icon_svg)
    return path === "" ? "" : (path.indexOf("file://") === 0 ? path : "file://" + path)
  }

  // -------------------------------------------------------------- pieces

  // A provider's logo, inked in one colour through its alpha, with the bar
  // glyph standing in while the logo is missing or failed.
  component BrandMark: Item {
    id: brandMark

    property var entry: null
    property color ink: root.foreground
    property color glyphColor: root.accentColor
    property real size: Style.font.body

    width: size
    height: size

    Image {
      id: brandMarkImage
      anchors.fill: parent
      source: root.markSource(brandMark.entry)
      sourceSize.width: brandMark.size * 2
      sourceSize.height: brandMark.size * 2
      fillMode: Image.PreserveAspectFit
      visible: false
    }

    Rectangle {
      id: brandMarkInk
      anchors.fill: parent
      color: brandMark.ink
      visible: false
    }

    MultiEffect {
      anchors.fill: parent
      source: brandMarkInk
      visible: brandMarkImage.status === Image.Ready
      maskEnabled: true
      maskSource: brandMarkImage
      // The defaults make any non-zero alpha fully opaque, which
      // fattens a logo and fills in its fine strokes.
      maskThresholdMin: 0.5
      maskSpreadAtMin: 1.0
    }

    Text {
      textFormat: Text.PlainText
      anchors.centerIn: parent
      visible: brandMarkImage.status !== Image.Ready
      text: brandMark.entry ? String(brandMark.entry.glyph || "") : ""
      color: brandMark.glyphColor
      font.family: root.fontFamily
      font.pixelSize: brandMark.size
    }
  }

  // A label / meter / footnote triple. Every limit row and every history row
  // is one of these, which is what keeps the two sections visually identical.
  component MeterRow: Column {
    id: meterRow

    property string label: ""
    property string value: ""
    property real fraction: 0
    property string footnote: ""
    property string badge: ""
    property color badgeColor: root.dim
    property string tooltip: ""
    property bool emphasized: false
    property color fill: root.foreground
    // One stretch per credential, each its own share of the track; empty draws
    // the single bar.
    property var segments: []

    width: parent ? parent.width : 0
    spacing: Style.space(4)

    Item {
      width: parent.width
      height: labelText.implicitHeight

      Text {
        id: labelText
        textFormat: Text.PlainText
        anchors.left: parent.left
        text: meterRow.label
        color: meterRow.emphasized ? root.foreground : root.dim
        font.family: root.fontFamily
        font.pixelSize: Style.font.body
        font.bold: meterRow.emphasized
      }

      Text {
        textFormat: Text.PlainText
        anchors.right: parent.right
        text: meterRow.value
        color: meterRow.emphasized ? root.foreground : root.dim
        font.family: root.fontFamily
        font.pixelSize: Style.font.body
        font.bold: meterRow.emphasized
      }

      MouseArea {
        id: meterHover
        anchors.fill: parent
        hoverEnabled: meterRow.tooltip !== ""
        acceptedButtons: Qt.NoButton
      }

      PanelToolTip {
        visible: meterHover.containsMouse && meterRow.tooltip !== ""
        text: meterRow.tooltip
        fontFamily: root.fontFamily
      }
    }

    Row {
      id: segmentedTrack
      visible: meterRow.segments.length > 0
      width: parent.width
      spacing: Style.space(3)

      Repeater {
        model: meterRow.segments

        Rectangle {
          required property var modelData
          width: Math.max(0, (segmentedTrack.width - segmentedTrack.spacing * (meterRow.segments.length - 1))
                             * root.clamp(Number(modelData.width) || 0, 0, 1))
          height: Math.max(Style.space(4), Math.round(Style.spacing.controlHeight * 0.14))
          radius: height / 2
          color: root.track

          Rectangle {
            width: parent.width * root.clamp(Number(parent.modelData.fraction) || 0, 0, 1)
            height: parent.height
            radius: parent.radius
            color: root.toneColor(parent.modelData.tone)
            visible: width > 0
          }
        }
      }
    }

    Rectangle {
      visible: meterRow.segments.length === 0
      width: parent.width
      height: Math.max(Style.space(4), Math.round(Style.spacing.controlHeight * 0.14))
      radius: height / 2
      color: root.track

      Rectangle {
        width: Math.max(parent.height, parent.width * root.clamp(meterRow.fraction, 0, 1))
        height: parent.height
        radius: parent.radius
        color: meterRow.fill
        visible: meterRow.fraction > 0

        Behavior on width {
          NumberAnimation { duration: root.motion(160); easing.type: Easing.OutCubic }
        }
      }
    }

    // The badge keeps its own colour rather than joining the footnote string:
    // it carries the pace projection, and "ends ~120%" painted dim reads as a
    // caption instead of the warning it is.
    Row {
      visible: meterRow.footnote !== "" || meterRow.badge !== ""
      spacing: Style.space(6)

      Text {
        textFormat: Text.PlainText
        text: meterRow.footnote
        visible: text !== ""
        color: root.dim
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
      }

      Text {
        textFormat: Text.PlainText
        text: meterRow.badge
        visible: text !== ""
        color: meterRow.badgeColor
        font.family: root.fontFamily
        font.pixelSize: Style.font.caption
      }
    }
  }

  // Model rows read as a table: the share bar fills the row behind the label
  // instead of stacking under it, which keeps the whole panel on one screen.
  component TableRow: Item {
    id: tableRow

    property string label: ""
    property string value: ""
    property real fraction: 0
    property string tooltip: ""
    property bool emphasized: false

    width: parent ? parent.width : 0
    implicitHeight: rowLabel.implicitHeight + Style.spacing.lg

    Rectangle {
      anchors.fill: parent
      radius: Style.cornerRadius
      color: root.alpha(root.foreground, 0.05)
    }

    Rectangle {
      anchors.left: parent.left
      anchors.top: parent.top
      anchors.bottom: parent.bottom
      width: parent.width * root.clamp(tableRow.fraction, 0, 1)
      radius: Style.cornerRadius
      color: root.alpha(root.foreground, 0.14)

      Behavior on width {
        NumberAnimation { duration: root.motion(160); easing.type: Easing.OutCubic }
      }
    }

    Text {
      id: rowLabel
      textFormat: Text.PlainText
      text: tableRow.label
      color: root.foreground
      font.family: root.fontFamily
      font.pixelSize: Style.font.bodySmall
      font.bold: tableRow.emphasized
      elide: Text.ElideRight
      anchors.left: parent.left
      anchors.leftMargin: Style.space(8)
      anchors.right: rowValue.left
      anchors.rightMargin: Style.space(8)
      anchors.verticalCenter: parent.verticalCenter
    }

    Text {
      id: rowValue
      textFormat: Text.PlainText
      text: tableRow.value
      color: tableRow.emphasized ? root.foreground : root.dim
      font.family: root.fontFamily
      font.pixelSize: Style.font.bodySmall
      font.bold: true
      anchors.right: parent.right
      anchors.rightMargin: Style.space(8)
      anchors.verticalCenter: parent.verticalCenter
    }

    MouseArea {
      id: rowHover
      anchors.fill: parent
      hoverEnabled: tableRow.tooltip !== ""
      acceptedButtons: Qt.NoButton
    }

    PanelToolTip {
      visible: rowHover.containsMouse && tableRow.tooltip !== ""
      text: tableRow.tooltip
      fontFamily: root.fontFamily
    }
  }

  Usage {
    id: usage
    settings: root.settings
    // While the panel is up, the snapshot is re-read on a short cycle: the
    // reset countdowns are drawn against the clock at render time, so a panel
    // left open would otherwise sit on the countdown it opened with.
    live: root.opened
  }

  // Shells before 4.5 have no IpcRegistry and reach this over `qs ipc` instead.
  // Each bar builds a copy, and Quickshell warns about every handler past the
  // first for a target.
  IpcHandler {
    id: ipc
    target: root.ipcTarget
    enabled: typeof IpcRegistry === "undefined" || typeof IpcRegistry.leads !== "function" || IpcRegistry.leads(ipc, IpcRegistry.revision)
    onTargetChanged: if (typeof IpcRegistry !== "undefined" && typeof IpcRegistry.touch === "function") IpcRegistry.touch()
    Component.onCompleted: if (typeof IpcRegistry !== "undefined") IpcRegistry.register(ipc)
    Component.onDestruction: if (typeof IpcRegistry !== "undefined") IpcRegistry.unregister(ipc)
    function open(): void { root.open() }
    function close(): void { root.close() }
    function show(): void { root.open() }
    function hide(): void { root.close() }
    function toggle(): void { root.toggle() }
    function refresh(): string { usage.refreshNow(); return "ok" }
    function next(): string { root.selectProvider(root.providerIndex + 1); return "ok" }
  }

  // The bar sizes each widget from its implicit size, so a root without one
  // occupies no slot at all - the button still answers IPC, it just never
  // paints. Unlike the built-in agents widget this never self-hides: the panel
  // is the only way to reach the provider toggles, so the icon has to survive
  // having nothing enabled.
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  readonly property string barGlyph: barProvider ? String(barProvider.glyph || "󰊚") : "󰊚"

  // What the bar icon says on hover, resolved by the core so every frontend's
  // icon says the same thing. The tooltip is a plain-text bubble: the tier on
  // each line is dropped rather than mapped, the way the omarchy theme has the
  // meters collapse `good` and `warn` onto one foreground.
  readonly property string barTooltip: {
    var tip = barProvider ? barProvider.bar_tooltip : null
    if (!tip) return barProvider ? String(barProvider.label || barProvider.provider) : ""
    var lines = Array.isArray(tip.lines) ? tip.lines : []
    if (lines.length === 0) return String(tip.title || "")
    var out = []
    for (var i = 0; i < lines.length; i++)
      out.push(String(lines[i].label) + ": " + String(lines[i].value))
    return String(tip.title || "") + "\n" + out.join("\n")
  }

  readonly property string barText: barPercent != null ? barGlyph + " " + barPercent + "%" : barGlyph

  // WidgetButton rather than BarIconButton: the latter pins itself to a
  // one-glyph icon slot, which clips the percentage off.
  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    // A vertical bar has no room for the percentage, but an empty label would
    // leave the button invisible and unclickable - so it keeps the glyph.
    text: root.vertical ? root.barGlyph : root.barText
    hasVisualContent: text !== ""
    active: root.alarming
    // The core's hover summary, the same one the Plasma applet, the tray and
    // the GNOME extension carry. This was empty on the grounds that the panel
    // is one click away, which the first-party widgets can afford because
    // theirs open instantly - ours shells out. The bar tooltip is plain text,
    // so the tiers collapse the way the meters' do here.
    tooltipText: root.barTooltip

    onPressed: function(buttonCode) {
      if (buttonCode === Qt.RightButton) usage.refreshNow()
      else if (buttonCode === Qt.MiddleButton) root.openProviderUrl("dashboard_url", root.barProvider)
      else if (buttonCode === Qt.BackButton) root.openProviderUrl("status_url", root.barProvider)
      else root.toggle()
    }

    // One notch is one provider. The accumulator keeps a touchpad's sub-notch
    // deltas from either being dropped or spinning through the whole list.
    onWheelMoved: function(delta) {
      var wheel = Util.wheelSteps(root.wheelAccumulator, delta)
      root.wheelAccumulator = wheel.remainder
      if (wheel.steps === 0) return
      root.selectProvider(root.providerIndex - wheel.steps)
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: button
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: keyCatcher
    contentWidth: panel.fittedContentWidth(Style.space(380))
    contentHeight: panel.fittedContentHeight(column.implicitHeight, Style.space(680))

    PanelKeyCatcher {
      id: keyCatcher
      anchors.fill: parent

      onMoveRequested: function(dx, dy) {
        if (root.overview) {
          root.selectProvider(root.providerIndex + (dy || dx))
          root.keyboardSelection = true
          var item = overviewRows.itemAt(root.providerIndex)
          if (item) panelFlick.contentY = root.clamp(item.y - Style.space(50), 0, Math.max(0, panelFlick.contentHeight - panelFlick.height))
          return
        }
        if (!root.settingsOpen && dx !== 0) root.selectProvider(root.providerIndex + dx)
        if (dy !== 0)
          panelFlick.contentY = root.clamp(panelFlick.contentY + dy * Style.space(56), 0,
                                           Math.max(0, panelFlick.contentHeight - panelFlick.height))
      }
      onActivateRequested: root.overview ? root.viewDetails(root.providerIndex) : usage.refreshNow()
      onCloseRequested: root.close()
      onTabRequested: function(direction) { root.switchPanel(direction) }
      onTextKey: function(t) {
        if (t === "r" || t === "R") usage.refreshNow()
        else if (root.showPanel && t === "o" && root.providers.length > 1) root.togglePanelOption("overview")
        else if (root.showPanel && !root.overview && t === "t" && root.tokenTab) {
          root.preferredTokenTab = root.tokenTabs[(root.tokenIndex + 1) % root.tokenTabs.length].value
          Qt.callLater(root.revealTokenTab)
        }
        else if (root.showPanel && t === "x" && root.provider && root.provider.can_launch) usage.launch(root.provider.provider)
        else if (t === ",") root.openScreen(root.settingsOpen ? "panel" : "settings")
        // `.` next to `,`: h and l already move between providers, so the
        // obvious letter was taken.
        else if (t === ".") root.openScreen(root.historyOpen ? "panel" : "history")
        else if (root.historyOpen && /^[1-9]$/.test(t)) root.selectHistoryRange(Number(t) - 1)
        else if (root.settingsOpen && (t === "p" || t === "P")) root.cyclePin()
        else if (root.settingsOpen && (t === "y" || t === "Y")) usage.openSyncSetup()
        else if (root.settingsOpen && (t === "a" || t === "A")) root.togglePanelOption("active_credential_only")
        else if (root.settingsOpen && (t === "t" || t === "T")) root.togglePanelOption("plans_total")
        else if (root.settingsOpen && (t === "b" || t === "B")) root.togglePanelOption("split_bars")
        else if (t === "u" || t === "U") root.openProviderUrl("dashboard_url")
        else if (t === "s" || t === "S") root.openProviderUrl("status_url")
        else if ((t === "m" || t === "M") && usage.remudaServing && !usage.loading) usage.openRemuda()
        else if (t === "+" && usage.remudaServing && !usage.loading) usage.addRemudaAccount()
      }

      Flickable {
        id: panelFlick
        anchors.fill: parent
        contentWidth: width
        contentHeight: column.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.VerticalFlick
        interactive: contentHeight > height
        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

        Column {
          id: column
          width: panelFlick.width
          spacing: Style.space(12)

          // ---------- Update banner ----------
          Rectangle {
            visible: !!usage.updateStatus && usage.updateStatus.available === true
            width: parent.width
            height: updateRow.implicitHeight + Style.space(16)
            radius: Style.cornerRadius
            color: root.alpha(Commons.Color.accent, 0.12)

            Row {
              id: updateRow
              anchors.left: parent.left
              anchors.right: parent.right
              anchors.verticalCenter: parent.verticalCenter
              anchors.leftMargin: Style.space(10)
              anchors.rightMargin: Style.space(10)
              spacing: Style.space(10)

              Text {
                textFormat: Text.PlainText
                width: parent.width - (updateButton.visible ? updateButton.width + parent.spacing : 0)
                anchors.verticalCenter: parent.verticalCenter
                text: (usage.updateStatus && usage.updateStatus.latest
                  ? "TokenGauge v" + usage.updateStatus.latest + " is available"
                  : "A TokenGauge update is available")
                  + (usage.updateStatus && usage.updateStatus.upgraded_by
                    ? " - upgrade it with " + usage.updateStatus.upgraded_by
                    : "")
                color: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.bodySmall
                wrapMode: Text.WordWrap
              }

              Button {
                id: updateButton
                // `--update` refuses a binary a package manager owns.
                visible: !(usage.updateStatus && usage.updateStatus.upgraded_by)
                anchors.verticalCenter: parent.verticalCenter
                text: usage.t(usage.updating ? "Updating…" : "Update")
                bordered: true
                foreground: root.foreground
                accent: Commons.Color.accent
                fontFamily: root.fontFamily
                fontSize: Style.font.bodySmall
                onClicked: if (!usage.updating) usage.applyUpdate()
              }
            }
          }

          // ---------- Hero: brand mark · provider · plan ----------
          Column {
            id: header
            width: parent.width
            spacing: Style.space(2)
            HoverHandler { id: headerHover }
            readonly property string title: root.settingsOpen ? usage.t("Settings") : root.overview ? usage.t("Overview")
              : root.provider ? String(root.provider.label || root.provider.provider) : "TokenGauge"

            RowLayout {
              width: parent.width
              spacing: Style.space(12)

              Row {
                readonly property bool arrows: !root.settingsOpen && !root.overview && root.providers.length > 1
                PanelActionButton {
                  visible: parent.arrows
                  anchors.verticalCenter: parent.verticalCenter
                  iconText: ""
                  tooltipText: usage.t("Previous provider")
                  foreground: root.foreground
                  onClicked: root.selectProvider(root.providerIndex - 1)
                }
                BrandMark {
                  anchors.verticalCenter: parent.verticalCenter
                  entry: root.settingsOpen ? ({glyph: "󰒓"}) : root.overview || !root.provider ? ({glyph: "󰓅"}) : root.provider
                  ink: root.markColor
                  glyphColor: root.settingsOpen || root.overview ? Commons.Color.accent : root.accentColor
                  size: Style.font.display
                }
                PanelActionButton {
                  visible: parent.arrows
                  anchors.verticalCenter: parent.verticalCenter
                  iconText: ""
                  tooltipText: usage.t("Next provider")
                  foreground: root.foreground
                  onClicked: root.selectProvider(root.providerIndex + 1)
                }
              }

              Text {
                id: heading
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                textFormat: Text.PlainText
                text: header.title
                color: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.title
                font.bold: true
                elide: Text.ElideRight
              }

              Row {
                spacing: Style.space(4)
                PanelActionButton {
                  opacity: headerHover.hovered || activeFocus ? 1 : 0
                  iconText: "󰑐"
                  tooltipText: root.provider && root.provider.refresh_hint
                    ? "Refresh  r\n" + root.provider.refresh_hint
                    : "Refresh  r"
                  enabled: !usage.loading
                  foreground: root.dim
                  hoverColor: root.foreground
                  fontFamily: root.fontFamily
                  onClicked: usage.refreshNow()
                }
                PanelActionButton {
                  opacity: headerHover.hovered || activeFocus || root.historyOpen ? 1 : 0
                  visible: !root.settingsOpen && !!root.provider
                  iconText: "󰄨"
                  tooltipText: usage.t("History") + "  ."
                  foreground: root.historyOpen ? Commons.Color.accent : root.dim
                  hoverColor: root.foreground
                  fontFamily: root.fontFamily
                  onClicked: root.openScreen(root.historyOpen ? "panel" : "history")
                }
                PanelActionButton {
                  opacity: headerHover.hovered || activeFocus ? 1 : 0
                  iconText: "󰀉"
                  tooltipText: usage.t("Open remuda") + "  m"
                  visible: usage.remudaServing
                  enabled: !usage.loading
                  foreground: root.dim
                  hoverColor: root.foreground
                  fontFamily: root.fontFamily
                  onClicked: usage.openRemuda()
                }
                PanelActionButton {
                  opacity: headerHover.hovered || activeFocus ? 1 : 0
                  iconText: "󰐕"
                  tooltipText: usage.t("Add an account in remuda") + "  +"
                  visible: usage.remudaServing
                  enabled: !usage.loading
                  foreground: root.dim
                  hoverColor: root.foreground
                  fontFamily: root.fontFamily
                  onClicked: usage.addRemudaAccount()
                }
                PanelActionButton {
                  visible: root.showPanel && !root.overview && !!root.provider && !!root.provider.can_launch
                  iconText: ""
                  tooltipText: usage.t("Start session") + "  x"
                  foreground: root.foreground
                  onClicked: usage.launch(root.provider.provider)
                }
                PanelActionButton {
                  iconText: "󰕮"
                  tooltipText: (root.overview ? usage.t("Details") : usage.t("Overview")) + "  o"
                  visible: root.showPanel && root.providers.length > 1
                  foreground: root.overview ? Commons.Color.accent : root.foreground
                  onClicked: root.togglePanelOption("overview")
                }
                PanelActionButton {
                  iconText: root.settingsOpen ? "" : "󰒓"
                  tooltipText: (root.settingsOpen ? usage.t("Back to the panel") : usage.t("Settings")) + "  ,"
                  foreground: root.settingsOpen ? Commons.Color.accent : root.dim
                  hoverColor: root.foreground
                  fontFamily: root.fontFamily
                  onClicked: root.openScreen(root.settingsOpen ? "panel" : "settings")
                }
              }
            }

            Text {
              id: planName
              x: heading.x
              width: parent.width - x
              textFormat: Text.PlainText
              text: !root.settingsOpen && !root.overview && root.provider
                ? String(root.provider.plan_label || "").toUpperCase() : ""
              visible: text !== ""
              color: Qt.darker(root.foreground, 1.4)
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
              font.bold: true
              font.letterSpacing: 1.2
              wrapMode: Text.Wrap
            }
          }

          // ---------- Error banner ----------
          Text {
            textFormat: Text.PlainText
            visible: root.errorText !== ""
            width: parent.width
            text: root.errorText
            color: root.urgent
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          // The provider is serving its last good numbers. Urgent rather than
          // dim for the same reason the banner is: the panel otherwise reads as
          // current.
          Text {
            textFormat: Text.PlainText
            visible: root.showPanel && !root.overview && !!root.provider && root.provider.stale === true
            width: parent.width
            text: usage.t("Showing last known values")
            color: root.urgent
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
          }

          Text {
            textFormat: Text.PlainText
            visible: root.showPanel && !root.provider && root.errorText === ""
            width: parent.width
            topPadding: Style.space(24)
            text: usage.loading ? usage.t("Refreshing…") : usage.t("No provider usage yet.\nEnable one in the settings below.")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
          }

          Repeater {
            id: overviewRows
            model: root.providers
            Column {
              id: summary
              visible: root.overview
              required property int index
              required property var modelData
              readonly property bool reveal: root.keyboardSelection ? index === root.providerIndex : rowHover.hovered
              readonly property bool pinned: usage.primary.toLowerCase() === usage.rowId(modelData)
              width: column.width
              spacing: Style.space(6)
              HoverHandler {
                id: rowHover
                enabled: root.overview
                onHoveredChanged: {
                  var id = String(summary.modelData.provider)
                  if (hovered) {
                    root.keyboardSelection = false
                    root.hoveredProviderId = id
                  } else if (root.hoveredProviderId === id) root.hoveredProviderId = ""
                }
              }
              Rectangle { width: parent.width; height: 1; color: root.track }

              RowLayout {
                width: parent.width
                spacing: Style.space(6)
                BrandMark {
                  entry: summary.modelData
                  ink: summary.modelData.mark_color || root.foreground
                  size: Style.font.title
                }
                RowLayout {
                  Layout.fillWidth: true
                  spacing: Style.space(8)
                  TapHandler { onTapped: root.viewDetails(summary.index) }
                  Text {
                    textFormat: Text.PlainText
                    text: summary.modelData.label || summary.modelData.provider
                    color: summary.reveal ? Commons.Color.accent : root.foreground
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.body
                    font.bold: true
                  }
                  Text {
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    text: summary.modelData.plan_label || ""
                    color: root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                    elide: Text.ElideRight
                  }
                }
                PanelActionButton {
                  opacity: summary.reveal || summary.pinned ? 1 : 0
                  iconText: summary.pinned ? "" : ""
                  tooltipText: usage.t("Pin to bar")
                  foreground: summary.pinned ? Commons.Color.accent : root.dim
                  onClicked: usage.setPrimary(summary.pinned ? "highest" : usage.rowId(summary.modelData))
                }
                PanelActionButton {
                  visible: !!summary.modelData.can_launch
                  iconText: ""
                  tooltipText: usage.t("Start session") + " · " + summary.modelData.label
                  foreground: root.foreground
                  onClicked: usage.launch(summary.modelData.provider)
                }
              }
              Repeater {
                model: summary.modelData.overview || []
                RowLayout {
                  id: line
                  required property var modelData
                  readonly property bool metered: modelData.fraction != null
                  width: summary.width
                  spacing: Style.space(8)
                  HoverHandler { id: meterHover }
                  PanelToolTip {
                    visible: meterHover.hovered && text !== ""
                    text: line.modelData.tooltip || ""
                    fontFamily: root.fontFamily
                    width: Math.min(implicitWidth, line.width)
                  }
                  TapHandler { onTapped: root.viewDetails(summary.index) }
                  Text {
                    Layout.preferredWidth: line.metered ? Style.space(86) : -1
                    Layout.fillWidth: !line.metered
                    textFormat: Text.PlainText
                    text: line.modelData.label
                    color: line.metered ? root.dim : root.toneColor(line.modelData.tone)
                    wrapMode: line.metered ? Text.NoWrap : Text.WordWrap
                    elide: Text.ElideRight
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                  Text {
                    textFormat: Text.PlainText
                    text: line.modelData.value
                    opacity: !line.metered || summary.reveal || line.modelData.tone === "critical" ? 1 : 0
                    Layout.preferredWidth: line.metered ? Style.space(40) : -1
                    horizontalAlignment: Text.AlignRight
                    color: root.toneColor(line.modelData.tone)
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                  Rectangle {
                    visible: line.metered
                    Layout.fillWidth: true
                    implicitHeight: Style.space(4)
                    radius: height / 2
                    color: root.track
                    Rectangle {
                      width: parent.width * (line.modelData.fraction || 0)
                      height: parent.height
                      radius: parent.radius
                      color: root.toneColor(line.modelData.tone)
                    }
                    Rectangle {
                      visible: line.modelData.marker != null
                      x: (parent.width - width) * (line.modelData.marker || 0)
                      anchors.verticalCenter: parent.verticalCenter
                      width: Style.space(2)
                      height: Style.space(10)
                      color: root.dim
                    }
                  }
                  Text {
                    visible: line.metered
                    Layout.preferredWidth: Style.space(80)
                    textFormat: Text.PlainText
                    text: line.modelData.reset
                    horizontalAlignment: Text.AlignRight
                    elide: Text.ElideRight
                    color: root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.caption
                  }
                }
              }
            }
          }

          // ---------- Panel sections ----------
          // The core hands over an ordered list of sections; a section knows
          // its own kind, and each kind has exactly one delegate below. A new
          // section in the core appears here with no edit to this file.
          Repeater {
            id: detailSections
            model: root.sections

            Column {
              id: section
              required property var modelData
              readonly property bool tabbed: root.tokenTabs.some(tab => tab.value === modelData.id)
              width: parent ? parent.width : 0
              visible: root.showPanel && !root.overview && (!tabbed || (root.tokenTab && root.tokenTab.value === modelData.id))
              height: visible ? implicitHeight : 0
              spacing: modelData.kind === "meters" ? Style.space(10)
                     : modelData.kind === "bars" ? Style.space(4)
                     : Style.space(6)

              Column {
                width: parent.width
                spacing: Style.space(2)

                RowLayout {
                  width: parent.width
                  spacing: Style.space(8)

                  PanelSectionHeader {
                    Layout.fillWidth: true
                    text: section.tabbed && root.tokenTab ? root.tokenTab.heading : section.modelData.title
                    foreground: root.foreground
                    fontFamily: root.fontFamily
                    wrapMode: Text.WordWrap
                  }

                  ButtonGroup {
                    visible: section.tabbed
                    options: section.tabbed ? root.tokenTabs : []
                    value: root.tokenTab ? root.tokenTab.value : ""
                    foreground: root.foreground
                    fontFamily: root.fontFamily
                    fontSize: Style.font.caption
                    spacing: Style.space(4)
                    onChanged: function(value) { root.preferredTokenTab = value }
                  }
                }

                Text {
                  textFormat: Text.PlainText
                  visible: !!parent.parent.modelData.note
                  width: parent.width
                  text: parent.parent.modelData.note || ""
                  color: root.dim
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.caption
                  wrapMode: Text.WordWrap
                }
              }

              Repeater {
                model: parent.modelData.kind === "meters" ? parent.modelData.rows : []

                MeterRow {
                  required property var modelData
                  label: modelData.label
                  value: modelData.value
                  fraction: Number(modelData.fraction) || 0
                  fill: root.toneColor(modelData.tone)
                  segments: modelData.segments && modelData.segments.length > 0 ? modelData.segments : []
                  footnote: root.present(modelData.footnote)
                  badge: root.present(modelData.badge)
                  badgeColor: root.toneColor(modelData.badge_tone)
                  tooltip: root.present(modelData.tooltip)
                }
              }

              Repeater {
                model: parent.modelData.kind === "bars" ? parent.modelData.rows : []

                TableRow {
                  required property var modelData
                  label: modelData.label
                  value: root.joinValue(modelData)
                  fraction: Number(modelData.fraction) || 0
                  emphasized: modelData.emphasized === true
                  tooltip: root.present(modelData.tooltip)
                }
              }

              Repeater {
                model: parent.modelData.kind === "rows" ? parent.modelData.rows : []

                Item {
                  id: keyRow
                  required property var modelData
                  width: parent.width
                  height: keyRowLines.height

                  Column {
                    id: keyRowLines
                    width: parent.width
                    spacing: Style.space(2)

                    Item {
                      width: parent.width
                      height: rowLabelText.implicitHeight

                      Text {
                        id: rowLabelText
                        textFormat: Text.PlainText
                        anchors.left: parent.left
                        text: keyRow.modelData.label
                        color: root.dim
                        font.family: root.fontFamily
                        font.pixelSize: Style.font.body
                      }

                      Text {
                        textFormat: Text.PlainText
                        anchors.right: parent.right
                        text: keyRow.modelData.value
                        color: root.foreground
                        font.family: root.fontFamily
                        font.pixelSize: Style.font.body
                      }
                    }

                    // A badge and a suffix beside the label leave a sentence
                    // fighting over what is left of a narrow popup, so they
                    // drop to a caption line. It tracks the right edge because
                    // that is where the figure it qualifies sits.
                    Item {
                      width: parent.width
                      height: keyRowCaption.height
                      visible: rowBadgeText.text !== "" || rowSuffixText.text !== ""

                      Row {
                        id: keyRowCaption
                        anchors.right: parent.right
                        spacing: Style.space(6)

                        Text {
                          id: rowBadgeText
                          textFormat: Text.PlainText
                          visible: text !== ""
                          text: root.present(keyRow.modelData.badge)
                          color: root.toneColor(keyRow.modelData.badge_tone)
                          font.family: root.fontFamily
                          font.pixelSize: Style.font.caption
                        }

                        Text {
                          id: rowSuffixText
                          textFormat: Text.PlainText
                          visible: text !== ""
                          // The trend badge carries an arrow, which falls back
                          // to a font with taller metrics; top-aligned in a Row
                          // that lands the two strings on different baselines.
                          anchors.baseline: rowBadgeText.visible ? rowBadgeText.baseline : undefined
                          width: Math.min(implicitWidth, keyRow.width
                            - (rowBadgeText.visible ? rowBadgeText.width + keyRowCaption.spacing : 0))
                          elide: Text.ElideRight
                          // The separator divides a badge from a suffix, so a
                          // row with no badge must not open on one.
                          text: root.present(keyRow.modelData.suffix) === ""
                            ? ""
                            : (rowBadgeText.visible ? "\u00b7  " : "")
                              + root.present(keyRow.modelData.suffix)
                          color: root.dim
                          font.family: root.fontFamily
                          font.pixelSize: Style.font.caption
                        }
                      }
                    }
                  }

                  // The suffix is the spec's ellipsized copy for surfaces that
                  // cannot wrap; the tooltip carries the whole sentence.
                  MouseArea {
                    id: keyHover
                    anchors.fill: parent
                    hoverEnabled: root.present(keyRow.modelData.tooltip) !== ""
                    acceptedButtons: Qt.NoButton
                  }

                  PanelToolTip {
                    visible: keyHover.containsMouse && root.present(keyRow.modelData.tooltip) !== ""
                    text: root.present(keyRow.modelData.tooltip)
                    fontFamily: root.fontFamily
                  }
                }
              }
            }
          }


          // ---------- History ----------
          // Every range is resolved in the core and carried on the row, so
          // this draws a chart and formats none of it.
          PanelSectionHeader {
            visible: root.historyOpen
            width: parent.width
            text: usage.t("HISTORY")
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          Column {
            width: parent.width
            visible: root.historyOpen
            height: visible ? implicitHeight : 0
            spacing: Style.space(8)

            Row {
              spacing: Style.space(10)
              Repeater {
                model: root.historyOpen && root.history ? root.history.series : []

                Text {
                  textFormat: Text.PlainText
                  required property int index
                  required property var modelData
                  text: modelData.label
                  color: index === root.historyRange ? root.foreground : root.dim
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.caption
                  MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.historyRange = parent.index
                  }
                }
              }
            }

            // No provider row at all, or a snapshot written by a daemon older
            // than this widget, which carries no `history` field. Without this
            // the screen hides the panel and draws nothing, which reads as the
            // widget having broken.
            Text {
              textFormat: Text.PlainText
              width: parent.width
              visible: root.historySeries === null
              text: usage.t("No history yet.")
              color: root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }

            Text {
              textFormat: Text.PlainText
              width: parent.width
              visible: root.historySeries !== null
              text: root.historySeries
                ? root.historySeries.token_summary || root.historySeries.total_usd + "  ·  "
                  + root.historySeries.total_tokens + " tokens  ·  avg "
                  + root.historySeries.average_usd
                : ""
              color: root.foreground
              font.family: root.fontFamily
              font.pixelSize: Style.font.body
              elide: Text.ElideRight
            }

            Text {
              textFormat: Text.PlainText
              width: parent.width
              visible: root.historySeries !== null && root.historySeries.empty
              text: usage.t("Nothing spent in this range.")
              color: root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
            }

            Canvas {
              id: historyChart
              width: parent.width
              // At 120 the chart left most of the popup empty under it.
              height: Style.space(170)
              visible: root.historySeries !== null && !root.historySeries.empty
              readonly property var points: root.historySeries && !root.historySeries.empty
                                            ? root.historySeries.points : []
              onPointsChanged: requestPaint()
              onPaint: {
                var ctx = getContext("2d")
                ctx.reset()
                var n = points.length
                if (n === 0)
                  return
                // Wide steps get a gap; ninety days of bars have none to spare.
                var gap = n <= 12 ? 2 : (n <= 31 ? 1 : 0)
                var w = Math.max(1, (width - gap * (n - 1)) / n)
                for (var i = 0; i < n; i++) {
                  var p = points[i]
                  // A floor of one pixel: a step that spent a little must never
                  // draw as a step that spent nothing.
                  var h = p.fraction > 0 ? Math.max(1, p.fraction * height) : 0
                  // The step in progress carries the dim tone *and* the
                  // reduced alpha below; taking both drew it as a grey ghost
                  // that read as chrome rather than as this month so far. The
                  // alpha is the signal, the fill stays the series colour.
                  ctx.fillStyle = String(p.tone) === "critical"
                    ? root.urgent : root.foreground
                  ctx.globalAlpha = p.partial ? 0.45 : 1.0
                  ctx.fillRect(i * (w + gap), height - h, w, h)
                }
              }
            }

            Item {
              width: parent.width
              visible: historyChart.visible
              height: firstStep.implicitHeight

              Text {
                textFormat: Text.PlainText
                id: firstStep
                anchors.left: parent.left
                text: root.historySeries && root.historySeries.points.length > 0
                  ? root.historySeries.points[0].full_label : ""
                color: root.dim
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
              Text {
                textFormat: Text.PlainText
                anchors.right: parent.right
                text: root.historySeries && root.historySeries.points.length > 0
                  ? root.historySeries.points[root.historySeries.points.length - 1].full_label
                  : ""
                color: root.dim
                font.family: root.fontFamily
                font.pixelSize: Style.font.caption
              }
            }

            Text {
              textFormat: Text.PlainText
              width: parent.width
              visible: root.history !== null
              text: root.history
                ? [root.history.covers].concat(root.history.notes || []).join("  ·  ")
                : ""
              color: root.dim
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }
          }

          // ---------- Settings ----------
          PanelSectionHeader {
            visible: root.settingsOpen
            width: parent.width
            text: usage.t("PROVIDERS")
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          // Thirteen switch rows outgrew the pane, so the providers are a grid
          // of chips, lit while enabled.
          Grid {
            id: providerGrid
            visible: root.settingsOpen
            width: parent.width
            columns: Math.max(1, Math.floor((width + columnSpacing) / (Style.space(120) + columnSpacing)))
            columnSpacing: Style.space(6)
            rowSpacing: Style.space(6)

            readonly property real chipWidth: (width - columnSpacing * (columns - 1)) / columns

            Repeater {
              model: usage.allProviders

              Rectangle {
                id: providerChip
                required property var modelData
                readonly property string providerId: String(modelData)
                readonly property bool enabledNow: usage.enabledProviders.indexOf(providerId) >= 0

                width: providerGrid.chipWidth
                height: Math.round(Style.font.body * 2.4)
                color: enabledNow ? root.alpha(Commons.Color.accent, 0.16)
                  : chipMouse.containsMouse ? root.alpha(root.foreground, 0.06) : "transparent"
                border.width: 1
                border.color: enabledNow ? Commons.Color.accent : root.alpha(root.foreground, 0.22)
                opacity: usage.loading ? 0.6 : 1

                Accessible.role: Accessible.CheckBox
                Accessible.name: root.providerLabel(providerId)
                Accessible.checkable: true
                Accessible.checked: enabledNow
                Accessible.onToggleAction: if (!usage.loading) usage.setProvider(providerId, !enabledNow)
                Accessible.onPressAction: if (!usage.loading) usage.setProvider(providerId, !enabledNow)

                Row {
                  anchors.left: parent.left
                  anchors.right: parent.right
                  anchors.leftMargin: Style.space(10)
                  anchors.rightMargin: Style.space(8)
                  anchors.verticalCenter: parent.verticalCenter
                  spacing: Style.space(8)

                  BrandMark {
                    id: chipMark
                    anchors.verticalCenter: parent.verticalCenter
                    entry: root.catalogEntry(providerChip.providerId)
                    size: Style.font.body
                    ink: !providerChip.enabledNow ? root.dim
                      : chipMark.entry && root.present(chipMark.entry.mark_color) !== "" ? chipMark.entry.mark_color
                      : root.foreground
                    glyphColor: ink
                  }

                  Text {
                    textFormat: Text.PlainText
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width - Style.font.body - parent.spacing
                    text: root.providerLabel(providerChip.providerId)
                    color: providerChip.enabledNow ? root.foreground : root.dim
                    font.family: root.fontFamily
                    font.pixelSize: Style.font.body
                    elide: Text.ElideRight
                  }
                }

                MouseArea {
                  id: chipMouse
                  anchors.fill: parent
                  hoverEnabled: true
                  enabled: !usage.loading
                  cursorShape: Qt.PointingHandCursor
                  onClicked: usage.setProvider(providerChip.providerId, !providerChip.enabledNow)
                }
              }
            }
          }

          Text {
            visible: root.settingsOpen && usage.allProviders.indexOf("local") >= 0
            width: parent.width
            textFormat: Text.PlainText
            text: usage.t("Local counts tokens from self-hosted models in Pi, Codex and OpenCode.")
            wrapMode: Text.WordWrap
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
            color: root.foreground
          }

          PanelSectionHeader {
            visible: root.settingsOpen
            width: parent.width
            text: usage.t("PIN TO BAR")
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          Flow {
            visible: root.settingsOpen
            width: parent.width
            spacing: Style.spacing.md
            Repeater {
              model: ["highest"].concat(usage.enabledProviders)
              Ui.Button {
                required property string modelData
                text: modelData === "highest" ? usage.t("Highest usage") : root.providerLabel(modelData)
                selected: modelData === (usage.primary.toLowerCase() || "highest")
                bordered: true
                foreground: root.foreground
                accent: Commons.Color.accent
                fontFamily: root.fontFamily
                onClicked: usage.setPrimary(modelData)
              }
            }
          }

          PanelSectionHeader {
            visible: root.settingsOpen
            width: parent.width
            text: usage.t("SEVERAL CREDENTIALS")
            foreground: root.foreground
            fontFamily: root.fontFamily
          }

          Column {
            width: parent.width
            spacing: Style.space(6)
            visible: root.settingsOpen

            Repeater {
              model: [
                { key: "active_credential_only", label: "a  " + usage.t("Active credential only") },
                { key: "split_bars", label: "b  " + usage.t("Split ALL PLANS bars") }
              ]

              Item {
                required property var modelData
                width: parent.width
                height: optionToggle.implicitHeight

                Text {
                  textFormat: Text.PlainText
                  anchors.left: parent.left
                  anchors.verticalCenter: parent.verticalCenter
                  text: parent.modelData.label
                  color: root.foreground
                  font.family: root.fontFamily
                  font.pixelSize: Style.font.body
                }

                ToggleSwitch {
                  id: optionToggle
                  anchors.right: parent.right
                  anchors.verticalCenter: parent.verticalCenter
                  checked: usage.panelOptions[parent.modelData.key] === true
                  busy: usage.loading
                  foreground: root.foreground
                  accent: Commons.Color.accent
                  onToggled: root.togglePanelOption(parent.modelData.key)
                }
              }
            }
          }

          Text {
            textFormat: Text.PlainText
            visible: root.settingsOpen
            text: "t  " + usage.t("ALL PLANS")
            color: root.foreground
            font.family: root.fontFamily
            font.pixelSize: Style.font.body
          }

          ButtonGroup {
            visible: root.settingsOpen
            width: parent.width
            foreground: root.foreground
            accent: Commons.Color.accent
            fontFamily: root.fontFamily
            options: [
              { value: "weighted", label: usage.t("Weighted") },
              { value: "absolute", label: usage.t("Absolute") }
            ]
            value: usage.panelOptions.plans_total
            onChanged: function(value) { usage.setPanel("plans_total", value) }
          }

          ButtonGroup {
            visible: root.settingsOpen
            width: parent.width
            foreground: root.foreground
            accent: Commons.Color.accent
            fontFamily: root.fontFamily
            options: [
              { value: "auto", label: usage.t("System") },
              { value: "en", label: "English" },
              { value: "fr", label: "Français" }
            ]
            value: usage.panelOptions.language
            onChanged: function(value) { usage.setPanel("language", value) }
          }

          Text {
            textFormat: Text.PlainText
            visible: root.settingsOpen
            width: parent.width
            topPadding: Style.space(4)
            text: usage.t("Click a provider to toggle it, p walks the pin, a, b and t switch how several credentials are drawn, y sets up fleet sync so tokens and cost add up across your machines, u and s open the provider's usage dashboard and status page. Thresholds, refresh interval, and the click action live in ~/.config/tokengauge/config.toml.")
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
            wrapMode: Text.WordWrap
          }

          Text {
            textFormat: Text.PlainText
            visible: root.settingsOpen
            width: parent.width
            wrapMode: Text.WordWrap
            // Both, because they are installed separately: `--update` replaces
            // binaries, and until the plugin directory is reinstalled it keeps
            // driving whatever QML this box already had.
            text: {
              if (usage.version === "") return "TokenGauge"
              if (usage.widgetVersion === "" || usage.widgetVersion === usage.version)
                return "TokenGauge v" + usage.version
              return "widget v" + usage.widgetVersion + ", binary v" + usage.version
                + " — reinstall: tokengauge-waybar --install-frontend omarchy"
            }
            color: root.dim
            font.family: root.fontFamily
            font.pixelSize: Style.font.caption
          }

          // ---------- Errors ----------
          Repeater {
            model: root.showPanel ? usage.errors : []

            Text {
              textFormat: Text.PlainText
              required property var modelData
              width: parent.width
              text: modelData.display || (root.providerLabel(modelData.provider) + ": " + modelData.message)
              color: root.urgent
              font.family: root.fontFamily
              font.pixelSize: Style.font.caption
              wrapMode: Text.WordWrap
            }
          }
        }
      }
    }
  }
}
