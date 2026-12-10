import QtQuick
import QtQuick.Templates as T
import Meridian

// A square entry of a collapsed pane: an icon or a process avatar, marked
// like a sidebar row when selected, named by a tooltip beside the strip.
T.AbstractButton {
    id: control

    property string iconName
    property string processName
    property string iconUrl
    property bool selected: false
    property bool onGround: true
    /// The tooltip opens on this side of the strip.
    property int tooltipEdge: Qt.RightEdge
    property string tooltip: text
    readonly property bool hasProcess: processName.length > 0

    signal contextMenuRequested(real x, real y)

    implicitWidth: Math.max(Theme.size.control + Theme.space.s2, Theme.size.minTarget)
    implicitHeight: implicitWidth
    hoverEnabled: true
    focusPolicy: Qt.StrongFocus
    padding: 0

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.selected: selected

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: point => control.contextMenuRequested(point.position.x, point.position.y)
    }

    MeridianTooltip {
        shown: control.hovered
        text: control.tooltip
        x: control.tooltipEdge === Qt.RightEdge ? control.width + Theme.space.s3 : -width - Theme.space.s3
        y: Math.round((control.height - height) / 2)
    }

    contentItem: Item {
        ProcessIcon {
            visible: control.hasProcess
            anchors.centerIn: parent
            name: control.processName
            iconUrl: control.iconUrl
        }
        MeridianIcon {
            visible: !control.hasProcess
            anchors.centerIn: parent
            name: control.iconName
            color: control.selected ? Theme.colors.accentInk
                 : control.hovered || control.down ? Theme.colors.ink : Theme.colors.inkMuted
            Behavior on color { ColorAnimation { duration: Motion.select } }
        }
    }

    background: Rectangle {
        radius: Theme.radius.md
        color: control.selected ? Theme.colors.accentSoft
             : control.down ? Theme.pressed(Theme.colors.groundHover)
             : control.hovered ? (control.onGround ? Theme.colors.groundHover : Theme.colors.paneHover)
             : Theme.clear(Theme.colors.groundHover)
        Behavior on color { ColorAnimation { duration: control.selected ? Motion.select : Motion.hoverFor(control.hovered) } }
        MeridianFocusRing {
            target: control
            shown: control.visualFocus
            targetRadius: Theme.radius.md
        }
    }
}
