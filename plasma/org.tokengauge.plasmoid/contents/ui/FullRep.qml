import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.plasma.plasmoid
import org.kde.plasma.components as PlasmaComponents
import org.kde.plasma.extras as PlasmaExtras
import org.kde.kirigami as Kirigami

Item {
    id: full

    Layout.minimumWidth: Kirigami.Units.gridUnit * 22
    Layout.minimumHeight: Kirigami.Units.gridUnit * 22
    Layout.preferredWidth: Kirigami.Units.gridUnit * 24
    Layout.preferredHeight: Kirigami.Units.gridUnit * 32

    readonly property bool overview: root.rows.length > 1 && root.panelOptions.overview && !settingsOpen && !historyOpen
    property bool settingsOpen: false
    property bool historyOpen: false
    // Which range the history pane is showing, as an index into its series.
    // Every range is already on the row, so cycling one is a rebind rather
    // than another `--json`.
    property int historyRange: 0

    // Settings and history are both second screens over the panel, and exactly
    // one of the three is up at a time. A year of bars does not belong above
    // the limit gauges, which is why history is a screen rather than a section.
    readonly property bool showPanel: !full.settingsOpen && !full.historyOpen && !full.overview

    function openScreen(which) {
        full.settingsOpen = which === "settings"
        full.historyOpen = which === "history"
    }

    readonly property var row: root.rows.length > 0 ? root.rows[root.selectedIndex] : null
    property string preferredTokenTab: ""
    readonly property var tokenTabs: row && Array.isArray(row.token_tabs) ? row.token_tabs : []
    readonly property var tokenTab: tokenTabs.find(tab => tab.value === preferredTokenTab) || tokenTabs[0] || null
    readonly property var history: full.row && full.row.history ? full.row.history : null
    readonly property var historySeries: full.history && Array.isArray(full.history.series)
                                         && full.history.series.length > 0
        ? full.history.series[Math.min(full.historyRange, full.history.series.length - 1)]
        : null

    // `toneColor` maps `normal` onto the dim text colour, which is right for a
    // badge and wrong for a chart fill: it would draw every complete step in
    // the same grey as the note under it. A frontend maps a tone onto its own
    // palette, and for a filled bar this one's `normal` is the accent.
    //
    // The step in progress carries the dim tone *and* gets reduced alpha below,
    // and taking both drew it as a grey ghost that read as chrome rather than
    // as this month's spend so far. The alpha is the signal; the fill stays the
    // series colour.
    function chartColor(point) {
        return String(point.tone) === "critical"
            ? root.toneColor(point.tone)
            : Kirigami.Theme.highlightColor
    }
    // The core's own list, never a guess: a hardcoded fallback here silently
    // hid every provider added since it was written.
    readonly property var oauthProviders: root.snapshot.providers || []
    readonly property var providerCatalog: root.snapshot.provider_catalog || []

    function providerLabel(id) {
        for (var i = 0; i < providerCatalog.length; i++)
            if (providerCatalog[i].id === id) return providerCatalog[i].label
        return id.charAt(0).toUpperCase() + id.slice(1)
    }

    // ---- reusable pieces -----------------------------------------------------

    function joinValue(row) {
        var suffix = String(row.suffix || "")
        return suffix === "" ? String(row.value || "") : row.value + "  ·  " + suffix
    }

    // The spec pads a tooltip's sub-tables - a day by model, a day by device -
    // with spaces, so they only line up in a monospace face, and the styled
    // tooltip wraps at 14 gridUnits, which a padded line already brushes
    // against. The attached tooltip carries neither font nor width, hence an
    // instance of our own.
    component MonoToolTip: PlasmaComponents.ToolTip {
        id: tip
        readonly property real maxTextWidth: Kirigami.Units.gridUnit * 30
        font.family: "monospace"
        contentItem: Item {
            implicitWidth: Math.min(tip.maxTextWidth, tipLabel.contentWidth)
            implicitHeight: tipLabel.implicitHeight
            PlasmaComponents.Label {
                id: tipLabel
                text: tip.text
                font: tip.font
                wrapMode: Text.Wrap
                // Device and model names come from a provider API, and rich
                // text would collapse the padding this whole component exists
                // to keep.
                textFormat: Text.PlainText
                Kirigami.Theme.colorSet: Kirigami.Theme.Tooltip
                Kirigami.Theme.inherit: false
                // Only a transport error is long enough to reach this; the
                // tables are far short of it and stay on one line each.
                onLineLaidOut: (line) => {
                    if (line.implicitWidth > tip.maxTextWidth)
                        line.width = tip.maxTextWidth
                }
            }
        }
    }

    // Label and value on one line, a full-width bar under it, then the reset
    // note and the pace badge. The limit gauges.
    component Meter: ColumnLayout {
        required property var modelData
        spacing: 2
        Layout.fillWidth: true

        RowLayout {
            Layout.fillWidth: true
            PlasmaComponents.Label {
                textFormat: Text.PlainText
                text: modelData.label
                Layout.fillWidth: true
                elide: Text.ElideRight
            }
            PlasmaComponents.Label {
                textFormat: Text.PlainText
                text: modelData.value
                color: root.toneColor(modelData.tone)
                font.bold: true
            }
        }
        // One stretch per credential, each its own share of the track.
        Item {
            id: segmented
            readonly property var segments: modelData.segments && modelData.segments.length > 0 ? modelData.segments : []
            visible: segments.length > 0
            Layout.fillWidth: true
            height: Kirigami.Units.gridUnit * 0.5
            Row {
                id: segmentRow
                anchors.fill: parent
                spacing: 2
                Repeater {
                    model: segmented.segments
                    Rectangle {
                        required property var modelData
                        width: Math.max(0, segmentRow.width - segmentRow.spacing * (segmented.segments.length - 1))
                               * Math.max(0, Math.min(1, Number(modelData.width) || 0))
                        height: segmentRow.height
                        radius: height / 2
                        color: Kirigami.Theme.backgroundColor
                        border.width: 1
                        border.color: Kirigami.Theme.disabledTextColor
                        Rectangle {
                            height: parent.height
                            radius: parent.radius
                            width: parent.width * Math.max(0, Math.min(1, Number(parent.modelData.fraction) || 0))
                            color: root.toneColor(parent.modelData.tone)
                        }
                    }
                }
            }
        }
        Rectangle {
            visible: segmented.segments.length === 0
            Layout.fillWidth: true
            height: Kirigami.Units.gridUnit * 0.5
            radius: height / 2
            color: Kirigami.Theme.backgroundColor
            border.width: 1
            border.color: Kirigami.Theme.disabledTextColor
            Rectangle {
                height: parent.height
                radius: parent.radius
                visible: modelData.fraction !== null && modelData.fraction !== undefined
                width: parent.width * Math.max(0, Math.min(1, Number(modelData.fraction) || 0))
                color: root.toneColor(modelData.tone)
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: String(modelData.footnote || "") !== "" || String(modelData.badge || "") !== ""
            PlasmaComponents.Label {
                textFormat: Text.PlainText
                text: modelData.footnote
                visible: text !== ""
                opacity: 0.7
                font: Kirigami.Theme.smallFont
            }
            PlasmaComponents.Label {
                textFormat: Text.PlainText
                text: modelData.badge
                visible: text !== ""
                color: root.toneColor(modelData.badge_tone)
                font: Kirigami.Theme.smallFont
            }
            Item { Layout.fillWidth: true }
        }
    }

    // One line per row with the share bar filling the row behind the text, so a
    // seven-day list and a model breakdown both stay on one screen.
    component BarRow: Item {
        required property var modelData
        Layout.fillWidth: true
        implicitHeight: barLabel.implicitHeight + Kirigami.Units.smallSpacing * 2

        Rectangle {
            anchors.fill: parent
            radius: 3
            color: Kirigami.Theme.alternateBackgroundColor
        }
        Rectangle {
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: parent.width * Math.max(0, Math.min(1, Number(modelData.fraction) || 0))
            radius: 3
            opacity: 0.35
            color: Kirigami.Theme.highlightColor
        }
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Kirigami.Units.smallSpacing
            anchors.rightMargin: Kirigami.Units.smallSpacing
            PlasmaComponents.Label {
                id: barLabel
                textFormat: Text.PlainText
                text: modelData.label
                font.bold: modelData.emphasized === true
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            PlasmaComponents.Label {
                textFormat: Text.PlainText
                text: full.joinValue(modelData)
                font.family: "monospace"
                font.bold: modelData.emphasized === true
            }
        }
        MonoToolTip {
            text: modelData.tooltip || ""
            visible: text !== "" && barHover.hovered
            delay: 300
        }
        HoverHandler { id: barHover }
    }

    // Label and value on one line; a badge and a suffix drop to a caption line
    // under it. The cost figures.
    component KeyRow: ColumnLayout {
        id: keyRow
        required property var modelData
        Layout.fillWidth: true
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            PlasmaComponents.Label {
                textFormat: Text.PlainText
                text: keyRow.modelData.label
                opacity: 0.85
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            PlasmaComponents.Label { textFormat: Text.PlainText; text: keyRow.modelData.value; font.family: "monospace" }
        }

        // Beside the label the two of them leave a sentence fighting over what
        // is left of a narrow popup. The caption line tracks the right edge,
        // because that is where the figure it qualifies sits.
        RowLayout {
            Layout.fillWidth: true
            visible: keyBadge.text !== "" || keySuffix.text !== ""

            Item { Layout.fillWidth: true }

            PlasmaComponents.Label {
                id: keyBadge
                textFormat: Text.PlainText
                text: keyRow.modelData.badge
                visible: text !== ""
                color: root.toneColor(keyRow.modelData.badge_tone)
                font: Kirigami.Theme.smallFont
                Layout.alignment: Qt.AlignBaseline
            }

            PlasmaComponents.Label {
                id: keySuffix
                textFormat: Text.PlainText
                // The separator divides a badge from a suffix, so a row with no
                // badge must not open on one.
                text: String(keyRow.modelData.suffix || "") === ""
                    ? ""
                    : (keyBadge.visible ? "·  " : "") + keyRow.modelData.suffix
                visible: text !== ""
                opacity: 0.6
                elide: Text.ElideRight
                font: Kirigami.Theme.smallFont
                Layout.alignment: Qt.AlignBaseline
                Layout.maximumWidth: implicitWidth
            }
        }

        // The suffix is the spec's ellipsized copy for surfaces that cannot
        // wrap; the tooltip carries the whole sentence.
        HoverHandler { id: keyHover }
        MonoToolTip {
            text: keyRow.modelData.tooltip || ""
            visible: text !== "" && keyHover.hovered
        }
    }

    component StartButton: PlasmaComponents.ToolButton {
        required property var entry
        visible: !!entry && !!entry.can_launch
        icon.name: "utilities-terminal"
        text: root.t("Start session") + (entry ? " · " + entry.label : "")
        display: QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.text: text
        QQC2.ToolTip.visible: hovered
        onClicked: root.launch(entry.provider)
    }

    component ProviderArrow: PlasmaComponents.ToolButton {
        required property int direction
        visible: root.rows.length > 1
        icon.name: direction < 0 ? "go-previous" : "go-next"
        text: direction < 0 ? root.t("Previous provider") : root.t("Next provider")
        display: QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.text: text
        QQC2.ToolTip.visible: hovered
        onClicked: root.stepSelection(direction)
    }

    // ---- layout --------------------------------------------------------------
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing

        RowLayout {
            Layout.fillWidth: true
            HoverHandler { id: headerHover }
            PlasmaExtras.Heading {
                level: 3
                text: full.settingsOpen ? root.t("Settings") : full.overview ? root.t("Overview") : "TokenGauge"
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            PlasmaComponents.ToolButton {
                opacity: Kirigami.Settings.tabletMode || headerHover.hovered || activeFocus ? 1 : 0
                icon.name: "view-refresh"
                display: QQC2.AbstractButton.IconOnly
                text: root.t("Refresh")
                onClicked: root.action("--refresh")
                // An IconOnly ToolButton shows no tooltip of its own, so each
                // header button sets one; this one adds the refresh age.
                QQC2.ToolTip.text: full.row && full.row.refresh_hint
                    ? root.t("Refresh") + "\n" + full.row.refresh_hint
                    : root.t("Refresh")
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: 300
            }
            PlasmaComponents.ToolButton {
                opacity: Kirigami.Settings.tabletMode || headerHover.hovered || activeFocus || full.historyOpen ? 1 : 0
                icon.name: "view-statistics"
                display: QQC2.AbstractButton.IconOnly
                text: root.t("History")
                checkable: true
                checked: full.historyOpen
                onClicked: full.openScreen(full.historyOpen ? "panel" : "history")
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: 300
            }
            PlasmaComponents.ToolButton {
                opacity: Kirigami.Settings.tabletMode || headerHover.hovered || activeFocus ? 1 : 0
                icon.name: "system-users"
                display: QQC2.AbstractButton.IconOnly
                text: root.t("Open remuda")
                visible: root.remudaServing
                onClicked: root.openRemuda()
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: 300
            }
            PlasmaComponents.ToolButton {
                opacity: Kirigami.Settings.tabletMode || headerHover.hovered || activeFocus ? 1 : 0
                icon.name: "list-add"
                display: QQC2.AbstractButton.IconOnly
                text: root.t("Add an account in remuda")
                visible: root.remudaServing
                onClicked: root.addRemudaAccount()
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: 300
            }
            PlasmaComponents.ToolButton {
                visible: root.rows.length > 1 && (full.overview || full.showPanel)
                icon.name: "view-list-details"
                display: QQC2.AbstractButton.IconOnly
                text: full.overview ? root.t("Details") : root.t("Overview")
                checked: full.overview
                onClicked: root.setPanel("overview", full.overview ? "false" : "true")
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
            }
            PlasmaComponents.ToolButton {
                icon.name: "configure"
                display: QQC2.AbstractButton.IconOnly
                text: root.t("Settings")
                checkable: true
                checked: full.settingsOpen
                onClicked: full.openScreen(full.settingsOpen ? "panel" : "settings")
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: 300
            }
        }

        // error banner
        PlasmaComponents.Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: root.lastError !== "" || ((full.showPanel || full.overview) && (root.snapshot.errors || []).length > 0)
            wrapMode: Text.WordWrap
            color: root.snapshot.theme && root.snapshot.theme.red ? root.snapshot.theme.red : "#f38ba8"
            text: root.lastError !== ""
                ? root.lastError
                : (root.snapshot.errors || []).map(function (e) { return e.display || (e.provider || "?") + ": " + (e.message || e.raw || "error") }).join("\n")
        }

        // update-available banner
        RowLayout {
            Layout.fillWidth: true
            visible: root.updateAvailable
            PlasmaComponents.Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: root.snapshot.theme && root.snapshot.theme.green ? root.snapshot.theme.green : "#a6e3a1"
                text: root.updateInfo && root.updateInfo.upgraded_by
                    ? root.t("Update available: v%1 - upgrade it with %2", root.updateInfo.latest, root.updateInfo.upgraded_by)
                    : root.updateInfo && root.updateInfo.latest
                    ? root.t("Update available: v%1", root.updateInfo.latest)
                    : root.t("Update available")
            }
            PlasmaComponents.Button {
                // `--update` refuses a binary a package manager owns.
                visible: !(root.updateInfo && root.updateInfo.upgraded_by)
                icon.name: "system-software-update"
                text: root.updating ? root.t("Updating…") : root.t("Update")
                // Disabled while an update is in flight so a double-trigger can't
                // race a second --update; root.updating resets when exec finishes
                // (success or failure), re-enabling on a failed update.
                enabled: !root.updating
                onClicked: root.applyUpdate()
            }
        }

        QQC2.ScrollView {
            id: scroll
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth

            ColumnLayout {
                width: scroll.availableWidth
                spacing: Kirigami.Units.smallSpacing

                Repeater {
                    model: root.rows
                    ColumnLayout {
                        id: summary
                        visible: full.overview
                        required property var modelData
                        readonly property bool pinned: String(root.primary || "").toLowerCase() === modelData.provider.toLowerCase()
                        Layout.fillWidth: true
                        HoverHandler { id: zone }
                        Kirigami.Separator { Layout.fillWidth: true }
                        RowLayout {
                            Layout.fillWidth: true
                            PlasmaComponents.ToolButton {
                                id: detail
                                Layout.fillWidth: true
                                Layout.minimumWidth: 0
                                icon.source: summary.modelData.icon_svg ? "file://" + summary.modelData.icon_svg : ""
                                text: [summary.modelData.label, summary.modelData.plan_label].filter(Boolean).join("  ")
                                onClicked: {
                                    root.selectedProviderId = summary.modelData.provider
                                    root.setPanel("overview", "false")
                                }
                            }
                            PlasmaComponents.ToolButton {
                                opacity: Kirigami.Settings.tabletMode || summary.pinned || zone.hovered || activeFocus ? 1 : 0
                                icon.name: summary.pinned ? "rating" : "rating-unrated"
                                text: root.t("Pin to bar")
                                display: QQC2.AbstractButton.IconOnly
                                QQC2.ToolTip.text: text
                                QQC2.ToolTip.visible: hovered
                                onClicked: root.pin(summary.pinned ? "highest" : summary.modelData.provider)
                            }
                            StartButton { entry: summary.modelData }
                        }
                        Repeater {
                            model: summary.modelData.overview || []
                            RowLayout {
                                id: line
                                required property var modelData
                                readonly property bool metered: modelData.fraction != null
                                Layout.fillWidth: true
                                HoverHandler { id: meterHover }
                                MonoToolTip {
                                    visible: meterHover.hovered && text !== ""
                                    text: line.modelData.tooltip || ""
                                }
                                TapHandler { onTapped: detail.clicked() }
                                PlasmaComponents.Label {
                                    Layout.preferredWidth: line.metered ? Kirigami.Units.gridUnit * 5 : -1
                                    Layout.fillWidth: !line.metered
                                    textFormat: Text.PlainText
                                    text: line.modelData.label
                                    wrapMode: line.metered ? Text.NoWrap : Text.WordWrap
                                    elide: Text.ElideRight
                                }
                                PlasmaComponents.Label {
                                    Layout.preferredWidth: line.metered ? Kirigami.Units.gridUnit * 2.5 : -1
                                    textFormat: Text.PlainText
                                    text: line.modelData.value
                                    opacity: Kirigami.Settings.tabletMode || !line.metered || zone.hovered || detail.activeFocus || line.modelData.tone === "critical" ? 1 : 0
                                    color: root.toneColor(line.modelData.tone)
                                    horizontalAlignment: Text.AlignRight
                                }
                                Rectangle {
                                    visible: line.metered
                                    Layout.fillWidth: true
                                    implicitHeight: Kirigami.Units.smallSpacing
                                    radius: height / 2
                                    color: Qt.alpha(Kirigami.Theme.textColor, 0.16)
                                    Rectangle {
                                        width: parent.width * (line.modelData.fraction || 0)
                                        height: parent.height
                                        radius: parent.radius
                                        color: root.toneColor(line.modelData.tone)
                                    }
                                    Rectangle {
                                        visible: line.modelData.marker != null
                                        anchors.verticalCenter: parent.verticalCenter
                                        width: 2
                                        height: parent.height * 2
                                        x: (parent.width - width) * (line.modelData.marker || 0)
                                        color: Kirigami.Theme.textColor
                                    }
                                }
                                PlasmaComponents.Label {
                                    visible: line.metered
                                    Layout.preferredWidth: Kirigami.Units.gridUnit * 5
                                    textFormat: Text.PlainText
                                    text: line.modelData.reset
                                    elide: Text.ElideRight
                                    horizontalAlignment: Text.AlignRight
                                }
                            }
                        }
                    }
                }

                // ---- provider card ----
                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    visible: full.showPanel && full.row === null
                    text: root.t("No provider data yet.")
                    opacity: 0.7
                }

                RowLayout {
                    Layout.fillWidth: true
                    visible: (full.showPanel || full.historyOpen) && full.row !== null
                    ProviderArrow { direction: -1 }
                    Image {
                        id: providerIcon
                        visible: !!full.row && !!full.row.icon_svg && status === Image.Ready
                        source: full.row && full.row.icon_svg ? "file://" + full.row.icon_svg : ""
                        fillMode: Image.PreserveAspectFit
                        Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                        Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                        sourceSize.height: 64
                    }
                    PlasmaComponents.Label {
                        visible: !providerIcon.visible && !!full.row
                        text: full.row ? full.row.glyph || "" : ""
                        font.family: "Symbols Nerd Font"
                    }
                    ProviderArrow { direction: 1 }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        PlasmaExtras.Heading {
                            level: 4
                            text: full.row ? (full.row.label || full.row.provider) : ""
                        }
                        PlasmaComponents.Label {
                            textFormat: Text.PlainText
                            visible: !!full.row && !!(full.row.plan_label || full.row.source)
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            text: full.row ? [full.row.plan_label, full.row.source].filter(Boolean).join(" · ") : ""
                            opacity: 0.7
                            font: Kirigami.Theme.smallFont
                        }
                    }
                    StartButton { entry: full.row }
                    PlasmaComponents.Label {
                        textFormat: Text.PlainText
                        visible: full.row && full.row.stale
                        text: root.t("stale")
                        color: root.snapshot.theme && root.snapshot.theme.yellow ? root.snapshot.theme.yellow : "#f9e2af"
                        font: Kirigami.Theme.smallFont
                    }
                }

                // The core hands over an ordered list of sections, each
                // naming its own kind; one delegate per kind draws it. A new
                // section in the core appears here with no edit to this file.
                Repeater {
                    model: full.row && Array.isArray(full.row.panel) ? full.row.panel : []

                    ColumnLayout {
                        id: section
                        required property var modelData
                        readonly property bool tabbed: full.tokenTabs.some(tab => tab.value === modelData.id)
                        visible: full.showPanel && (!tabbed || (full.tokenTab && full.tokenTab.value === modelData.id))
                        Layout.fillWidth: true
                        spacing: modelData.kind === "meters" ? Kirigami.Units.smallSpacing : 1

                        Kirigami.Separator { Layout.fillWidth: true }
                        RowLayout {
                            Layout.fillWidth: true
                            PlasmaComponents.Label {
                                Layout.fillWidth: true
                                textFormat: Text.PlainText
                                text: section.tabbed && full.tokenTab ? full.tokenTab.heading : section.modelData.title
                                font.bold: true
                                opacity: 0.85
                                wrapMode: Text.WordWrap
                            }
                            Repeater {
                                model: section.tabbed ? full.tokenTabs : []
                                PlasmaComponents.ToolButton {
                                    required property var modelData
                                    text: modelData.label
                                    checked: !!full.tokenTab && full.tokenTab.value === modelData.value
                                    onClicked: full.preferredTokenTab = modelData.value
                                }
                            }
                        }
                        PlasmaComponents.Label {
                            Layout.fillWidth: true
                            visible: !!modelData.note
                            textFormat: Text.PlainText
                            text: modelData.note || ""
                            font: Kirigami.Theme.smallFont
                            opacity: 0.6
                            wrapMode: Text.WordWrap
                        }
                        Repeater {
                            model: modelData.kind === "meters" ? modelData.rows : []
                            Meter {}
                        }
                        Repeater {
                            model: modelData.kind === "bars" ? modelData.rows : []
                            BarRow {}
                        }
                        Repeater {
                            model: modelData.kind === "rows" ? modelData.rows : []
                            KeyRow {}
                        }
                    }
                }

                // ---- history screen ----
                // The series are resolved in the core, every range at once, so
                // this draws a chart and formats nothing.
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: full.historyOpen
                    spacing: Kirigami.Units.smallSpacing

                    Flow {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing
                        Repeater {
                            model: full.historyOpen && full.history ? full.history.series : []
                            PlasmaComponents.Button {
                                required property int index
                                required property var modelData
                                text: modelData.label
                                checkable: true
                                checked: index === full.historyRange
                                highlighted: checked
                                onClicked: full.historyRange = index
                            }
                        }
                    }

                    // No provider row at all, or a snapshot written by a daemon
                    // older than this widget, which carries no `history` field.
                    // Without this the screen hides the panel and draws nothing,
                    // which reads as the widget having broken.
                    PlasmaComponents.Label {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        visible: full.historySeries === null
                        text: root.t("No history yet.")
                        opacity: 0.7
                    }

                    PlasmaComponents.Label {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        visible: full.historySeries !== null
                        text: full.historySeries
                            ? full.historySeries.token_summary || full.historySeries.total_usd + "  ·  "
                              + full.historySeries.total_tokens + " tokens"
                              + "  ·  avg " + full.historySeries.average_usd
                            : ""
                        elide: Text.ElideRight
                    }

                    PlasmaComponents.Label {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        visible: full.historySeries !== null && full.historySeries.empty
                        text: root.t("Nothing spent in this range.")
                        opacity: 0.7
                    }

                    Canvas {
                        id: historyChart
                        Layout.fillWidth: true
                        // The history screen has only a range strip, a totals
                        // line and two captions besides this, so at eight grid
                        // units the chart left a third of the popup empty
                        // underneath it.
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 12
                        visible: full.historySeries !== null && !full.historySeries.empty
                        readonly property var points: full.historySeries && !full.historySeries.empty
                                                      ? full.historySeries.points : []
                        onPointsChanged: requestPaint()
                        onPaint: {
                            var ctx = getContext("2d")
                            ctx.reset()
                            var n = points.length
                            if (n === 0)
                                return
                            // Wide steps get a gap between them; ninety days of
                            // bars do not have the room to spare.
                            var gap = n <= 12 ? 2 : (n <= 31 ? 1 : 0)
                            var w = Math.max(1, (width - gap * (n - 1)) / n)
                            for (var i = 0; i < n; i++) {
                                var p = points[i]
                                // A floor of one pixel: a step that spent
                                // something must never draw as a step that
                                // spent nothing.
                                var h = p.fraction > 0
                                    ? Math.max(1, p.fraction * height)
                                    : 0
                                ctx.fillStyle = full.chartColor(p)
                                // The step in progress is short because it is
                                // not over, so it is drawn as unfinished
                                // rather than as a fall.
                                ctx.globalAlpha = p.partial ? 0.45 : 1.0
                                ctx.fillRect(i * (w + gap), height - h, w, h)
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        visible: historyChart.visible
                        PlasmaComponents.Label {
                            textFormat: Text.PlainText
                            text: full.historySeries && full.historySeries.points.length > 0
                                ? full.historySeries.points[0].full_label : ""
                            opacity: 0.6
                            font: Kirigami.Theme.smallFont
                        }
                        Item { Layout.fillWidth: true }
                        PlasmaComponents.Label {
                            textFormat: Text.PlainText
                            text: full.historySeries && full.historySeries.points.length > 0
                                ? full.historySeries.points[full.historySeries.points.length - 1].full_label
                                : ""
                            opacity: 0.6
                            font: Kirigami.Theme.smallFont
                        }
                    }

                    PlasmaComponents.Label {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        visible: full.historyOpen && full.history
                        wrapMode: Text.WordWrap
                        opacity: 0.6
                        font: Kirigami.Theme.smallFont
                        text: full.history
                            ? [full.history.covers].concat(full.history.notes || []).join(" — ")
                            : ""
                    }
                }

                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignRight
                    visible: full.showPanel && full.row && full.row.updated
                    opacity: 0.5
                    font: Kirigami.Theme.smallFont
                    text: full.row && full.row.updated ? root.t("Updated %1", full.row.updated) : ""
                }

                // ---- settings pane ----
                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    visible: full.settingsOpen
                    text: root.t("Providers")
                    font.bold: true
                }
                Repeater {
                    model: full.settingsOpen ? full.oauthProviders : []
                    PlasmaComponents.CheckBox {
                        required property var modelData
                        text: full.providerLabel(modelData)
                        checked: (root.snapshot.enabled || []).indexOf(modelData) !== -1
                        onToggled: root.action("--set-provider " + modelData + "=" + (checked ? "true" : "false"))
                    }
                }
                PlasmaComponents.Label {
                    visible: full.settingsOpen && full.oauthProviders.includes("local")
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    text: root.t("Local counts tokens from self-hosted models in Pi, Codex and OpenCode.")
                    font: Kirigami.Theme.smallFont
                }
                Kirigami.Separator {
                    Layout.fillWidth: true
                    visible: full.settingsOpen
                }
                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    visible: full.settingsOpen
                    text: root.t("Several credentials")
                    font.bold: true
                }
                PlasmaComponents.CheckBox {
                    visible: full.settingsOpen
                    text: root.t("Active credential only")
                    checked: root.panelOptions.active_credential_only
                    onToggled: root.setPanel("active_credential_only", checked ? "true" : "false")
                }
                PlasmaComponents.CheckBox {
                    visible: full.settingsOpen
                    text: root.t("Split ALL PLANS bars")
                    checked: root.panelOptions.split_bars
                    onToggled: root.setPanel("split_bars", checked ? "true" : "false")
                }
                RowLayout {
                    visible: full.settingsOpen
                    spacing: Kirigami.Units.smallSpacing
                    PlasmaComponents.Label {
                        textFormat: Text.PlainText
                        text: root.t("ALL PLANS:")
                    }
                    PlasmaComponents.RadioButton {
                        text: root.t("Weighted")
                        checked: root.panelOptions.plans_total === "weighted"
                        onToggled: if (checked) root.setPanel("plans_total", "weighted")
                    }
                    PlasmaComponents.RadioButton {
                        text: root.t("Absolute")
                        checked: root.panelOptions.plans_total === "absolute"
                        onToggled: if (checked) root.setPanel("plans_total", "absolute")
                    }
                }
                RowLayout {
                    visible: full.settingsOpen
                    spacing: Kirigami.Units.smallSpacing
                    PlasmaComponents.Label {
                        textFormat: Text.PlainText
                        text: root.t("Language:")
                    }
                    PlasmaComponents.RadioButton {
                        text: root.t("System")
                        checked: root.panelOptions.language === "auto"
                        onToggled: if (checked) root.setPanel("language", "auto")
                    }
                    PlasmaComponents.RadioButton {
                        text: "English"
                        checked: root.panelOptions.language === "en"
                        onToggled: if (checked) root.setPanel("language", "en")
                    }
                    PlasmaComponents.RadioButton {
                        text: "Français"
                        checked: root.panelOptions.language === "fr"
                        onToggled: if (checked) root.setPanel("language", "fr")
                    }
                }
                Kirigami.Separator {
                    Layout.fillWidth: true
                    visible: full.settingsOpen
                }
                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    visible: full.settingsOpen
                    text: root.t("Fleet sync")
                    font.bold: true
                }
                PlasmaComponents.Button {
                    visible: full.settingsOpen
                    icon.name: "folder-sync"
                    text: root.t("Set up sync…")
                    onClicked: root.openSyncSetup()
                }
                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    visible: full.settingsOpen
                    wrapMode: Text.WordWrap
                    opacity: 0.7
                    text: root.t("Adds up tokens and cost across your machines. Opens in a terminal.")
                }
                Kirigami.Separator {
                    Layout.fillWidth: true
                    visible: full.settingsOpen
                }
                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    visible: full.settingsOpen
                    text: root.t("Pin to bar")
                    font.bold: true
                }
                PlasmaComponents.RadioButton {
                    visible: full.settingsOpen
                    text: root.t("Highest usage")
                    checked: !root.primary
                    onToggled: if (checked) root.pin("highest")
                }
                Repeater {
                    model: full.settingsOpen ? root.snapshot.enabled || [] : []
                    PlasmaComponents.RadioButton {
                        required property var modelData
                        text: full.providerLabel(modelData)
                        checked: root.primary === modelData
                        onToggled: if (checked) root.pin(modelData)
                    }
                }
                Kirigami.Separator {
                    Layout.fillWidth: true
                    visible: full.settingsOpen
                }
                PlasmaComponents.Label {
                    textFormat: Text.PlainText
                    visible: full.settingsOpen
                    opacity: 0.5
                    font: Kirigami.Theme.smallFont
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    // Both versions, because the applet and the binary are
                    // installed separately: `--update` replaces binaries, and
                    // until the applet is reinstalled it keeps driving whatever
                    // QML this box already had. Showing only the binary's
                    // version is what made that skew invisible.
                    text: {
                        var binary = root.snapshot.version || ""
                        var applet = ""
                        try {
                            applet = String(Plasmoid.metaData.version || "")
                        } catch (e) {
                            applet = ""
                        }
                        if (binary === "") return "TokenGauge"
                        if (applet === "" || applet === binary) return root.t("TokenGauge v%1", binary)
                        return root.t("applet v%1, binary v%2 - reinstall: tokengauge-waybar --install-frontend plasma",
                                    applet, binary)
                    }
                }
            }
        }
    }
}
