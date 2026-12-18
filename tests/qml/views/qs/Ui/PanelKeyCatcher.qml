import QtQuick

Item {
    signal moveRequested(int dx, int dy)
    signal activateRequested
    signal closeRequested
    signal tabRequested(int direction)
    signal textKey(string t)
}
