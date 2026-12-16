import QtQuick

Button {
    property var bar
    property bool hasVisualContent
    property bool active
    signal pressed(int code)
    signal wheelMoved(int delta)
}
