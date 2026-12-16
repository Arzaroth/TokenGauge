import QtQuick

Item {
    property var anchorItem
    property var owner
    property var bar
    property bool open
    property var focusTarget
    property real contentWidth
    property real contentHeight
    width: contentWidth
    height: contentHeight
    function fittedContentWidth(n) {
        return 348;
    }
    function fittedContentHeight(n, m) {
        return Math.min(n, m);
    }
}
