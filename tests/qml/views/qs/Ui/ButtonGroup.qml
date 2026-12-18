import QtQuick

Row {
    property var options: []
    property string value
    property color foreground
    property color accent
    property string fontFamily
    property real fontSize
    signal changed(string value)
}
