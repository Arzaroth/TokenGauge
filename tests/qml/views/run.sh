#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cp -r "$here/../stubs/." "$dir/"
cp -r "$here/qs" "$here/../Check.qml" "$here/../fixtures/panel.json" "$here"/*.qml "$dir/"
ln -s "$root/omarchy/arzaroth.tokengauge" "$dir/Widget"
cd "$dir"
echo 'IpcHandler 1.0 IpcHandler.qml' >> Quickshell/Io/qmldir
printf 'import QtQuick\nItem { property string target }\n' > Quickshell/Io/IpcHandler.qml

mkdir -p org/kde/plasma/{components,extras,plasmoid} Plasma
for module in components extras plasmoid; do
  echo "module org.kde.plasma.$module" > "org/kde/plasma/$module/qmldir"
done
for type in Label Button ToolButton ToolTip RadioButton CheckBox; do
  echo "$type 1.0 $type.qml" >> org/kde/plasma/components/qmldir
  printf 'import QtQuick.Controls as Controls\nControls.%s {}\n' "$type" > "org/kde/plasma/components/$type.qml"
done
echo 'Heading 1.0 Heading.qml' >> org/kde/plasma/extras/qmldir
printf 'import QtQuick\nText { property int level }\n' > org/kde/plasma/extras/Heading.qml
echo 'PlasmoidItem 1.0 PlasmoidItem.qml' >> org/kde/plasma/plasmoid/qmldir
echo 'singleton Plasmoid 1.0 Plasmoid.qml' >> org/kde/plasma/plasmoid/qmldir
cat > org/kde/plasma/plasmoid/PlasmoidItem.qml <<'QML'
import QtQuick
Item { property bool expanded; property string toolTipMainText; property int toolTipTextFormat; property string toolTipSubText }
QML
cat > org/kde/plasma/plasmoid/Plasmoid.qml <<'QML'
pragma Singleton
import QtQuick
QtObject { property var configuration: ({refreshInterval: 600}); property var metaData: ({version: "test"}) }
QML

ui="$root/plasma/org.tokengauge.plasmoid/contents/ui"
cp "$ui"/{Service,FullRep}.qml Plasma/
sed -e '/Plasmoid.icon:/d' -e '/compactRepresentation: CompactRep/d' \
    -e 's/fullRepresentation: FullRep {}/FullRep { anchors.fill: parent }/' "$ui/main.qml" > Plasma/Widget.qml

export QT_QPA_PLATFORM=offscreen QT_FORCE_STDERR_LOGGING=1 QML_XHR_ALLOW_FILE_READ=1 QT_QUICK_CONTROLS_STYLE=Basic
for view in omarchy plasma; do
  timeout 15 "${QML:-qml6}" -I . "$view.qml"
done
