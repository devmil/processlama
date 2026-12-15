import QtQuick

// One extent (a width or a height) of a view that is costly to resize, held
// while the window is being resized (Store.windowResizing): it follows `fit`
// when that grows and keeps its largest value when it shrinks, so the view
// changes size only when it must show more. The view's island clips the
// excess; when the resize ends the extent is `fit` again.
QtObject {
    /// The extent that fits the current window.
    required property real fit
    readonly property real value: Math.max(fit, _held)

    readonly property bool _holding: Store.windowResizing
    property real _held: 0

    on_HoldingChanged: _held = _holding ? fit : 0
    onFitChanged: if (_holding) _held = Math.max(_held, fit)
}
