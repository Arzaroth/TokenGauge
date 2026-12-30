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

# Only desktop services are faked. The actual controls, geometry, bindings and
# pointer events run under Qt Quick, including both provider image sources.
mkdir -p org/kde/kirigami
cat > org/kde/kirigami/qmldir <<'QML'
module org.kde.kirigami
singleton Units 1.0 Units.qml
singleton Theme 1.0 Theme.qml
singleton Settings 1.0 Settings.qml
Separator 1.0 Separator.qml
QML
cat > org/kde/kirigami/Theme.qml <<'QML'
pragma Singleton
import QtQuick
QtObject {
    property color backgroundColor: "white"
    property color alternateBackgroundColor: "lightgray"
    property color highlightColor: "blue"
    property color textColor: "black"
    property color disabledTextColor: "gray"
    property font smallFont: Qt.font({pixelSize: 12})
}
QML
cat > org/kde/kirigami/Units.qml <<'QML'
pragma Singleton
import QtQuick
QtObject {
    property int gridUnit: 18
    property int smallSpacing: 4
    property int largeSpacing: 8
    property var iconSizes: ({smallMedium: 16})
}
QML
printf 'pragma Singleton\nimport QtQuick\nQtObject { property bool tabletMode: false }\n' > org/kde/kirigami/Settings.qml
printf 'import QtQuick\nRectangle { implicitHeight: 1 }\n' > org/kde/kirigami/Separator.qml
# Asymmetric masks distinguish providers even when the shell recolours them.
for name in claude codex; do
  x=0
  if [[ $name == codex ]]; then x=8; fi
  printf '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect x="%s" y="2" width="8" height="12"/></svg>' "$x" > "$name.svg"
done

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
cp "$ui/Service.qml" Plasma/
# Attached Kirigami tooltip palette properties require a running Plasma shell.
sed -E '/Kirigami.Theme\.(colorSet|inherit):/d' "$ui/FullRep.qml" > Plasma/FullRep.qml
sed -e '/Plasmoid.icon:/d' -e '/compactRepresentation: CompactRep/d' \
    -e 's/fullRepresentation: FullRep {}/FullRep { anchors.fill: parent }/' "$ui/main.qml" > Plasma/Widget.qml

export QT_QUICK_BACKEND=rhi QT_FORCE_STDERR_LOGGING=1 QML_XHR_ALLOW_FILE_READ=1 QT_QUICK_CONTROLS_STYLE=Basic
qml=${QML:-$(command -v qml6 || echo /usr/lib/qt6/bin/qml)}
# CI uses a pinned Qt with Qt Quick Effects even on older Ubuntu images.
# Relay Qt.exit to the process so a failed assertion fails the job.
if [[ $qml == pyside6 ]]; then
  qml="$dir/quick-view"
  cat > "$qml" <<'PYTHON'
#!/usr/bin/env python3
import os
import sys
from PySide6.QtCore import QUrl
from PySide6.QtGui import QGuiApplication
from PySide6.QtQuick import QQuickView

app = QGuiApplication(sys.argv)
view = QQuickView()
view.engine().addImportPath(os.getcwd())
view.engine().exit.connect(app.exit)
view.setSource(QUrl.fromLocalFile(os.path.abspath(sys.argv[3])))
if view.status() == QQuickView.Error:
    sys.exit(1)
view.show()
sys.exit(app.exec())
PYTHON
  chmod +x "$qml"
fi
for view in omarchy plasma; do
  timeout 20 "$qml" -I . "$view.qml"
  timeout 20 "$qml" -I . "$view.qml" -- recorded
done
