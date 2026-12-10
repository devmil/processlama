import QtQuick
import Meridian

// The collapse and expand button of a side pane: the sidebar (left edge) and
// the inspector (right edge) share it, so both panes fold the same way. It
// keeps its place at the pane's top whether the pane is open or a strip.
MeridianIconButton {
    id: toggle

    /// Qt.LeftEdge for the sidebar, Qt.RightEdge for the inspector.
    property int edge: Qt.LeftEdge
    property bool open: true
    readonly property bool leading: edge === Qt.LeftEdge

    controlSize: MeridianButton.Small
    onGround: leading
    iconName: leading ? "panel-left" : "panel-right"
    text: leading ? (open ? L10n.t("collapseSidebar") : L10n.t("expandSidebar"))
                  : (open ? L10n.t("hideInspector") : L10n.t("showInspector"))
    // Closed, it points the way the pane opens.
    nudgeDirection: leading === open ? -1 : 1
}
