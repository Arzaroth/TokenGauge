import QtQuick

Item {
    property string text
    property string tooltipText
    property color foreground
    property color accent
    property color background
    property string fontFamily
    property real fontSize
    property bool selected
    property bool hasCursor
    property bool bordered
    property bool focusable
    property string iconText
    implicitWidth: text.length * 7 + 22
    implicitHeight: 28
    signal clicked
    signal hovered(bool h)
}
