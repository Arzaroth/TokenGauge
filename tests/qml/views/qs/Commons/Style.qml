pragma Singleton
import QtQuick

QtObject {
    property var font: ({
            family: "monospace",
            body: 13,
            title: 14,
            caption: 11,
            display: 20,
            bodySmall: 12
        })
    property var spacing: ({
            md: 6,
            lg: 10,
            controlHeight: 28
        })
    property int cornerRadius: 0
    function space(n) {
        return n;
    }
    function selectedFillFor(a, b) {
        return "#345";
    }
}
