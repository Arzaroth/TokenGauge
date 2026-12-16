import QtQuick

Item {
    property string title
    property string meta
    property color foreground
    property string fontFamily
    property Component iconComponent
    property Component trailingControl
    implicitHeight: 32
    Loader {
        sourceComponent: parent.trailingControl
    }
    Loader {
        sourceComponent: parent.iconComponent
    }
}
