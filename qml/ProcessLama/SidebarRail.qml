pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Templates as T
import Meridian

// The collapsed sidebar: its pinned processes, the live system, saved
// snapshots and saved filters as one column of icons, each named by a
// tooltip, so the shortcuts stay one click away.
Item {
    id: rail

    property var pinned: []
    property var snapshots: []
    property var filters: []
    property string selectedKey
    property string loadedPath
    signal snapshotMenuRequested(var snapshot, Item anchor, real x, real y)
    signal filterMenuRequested(string filter, Item anchor, real x, real y)

    readonly property var app: Store.app

    component Divider: Item {
        width: rail.width
        height: Theme.space.s5
        MeridianHairline {
            anchors.centerIn: parent
            width: parent.width - 2 * Theme.space.s4
        }
    }

    Flickable {
        id: scroller
        MeridianWheelScroll { flickable: scroller }
        anchors.fill: parent
        contentHeight: column.height
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        T.ScrollBar.vertical: MeridianScrollBar {}

        Column {
            id: column
            width: scroller.width
            spacing: Theme.space.s1

            Repeater {
                model: rail.pinned
                RailButton {
                    required property var modelData
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: modelData.name
                    tooltip: L10n.t("railPinnedProcess", [modelData.name, modelData.pid])
                    processName: modelData.name
                    iconUrl: modelData.iconUrl
                    selected: rail.selectedKey === modelData.key
                    onClicked: rail.app.selectProcess(modelData.key)
                }
            }
            Divider { visible: rail.pinned.length > 0 }

            RailButton {
                anchors.horizontalCenter: parent.horizontalCenter
                text: L10n.t("livePlatform", [Store.session.platform ?? ""])
                iconName: "activity"
                selected: rail.loadedPath.length === 0
                onClicked: rail.app.showLive()
            }
            Repeater {
                model: rail.snapshots
                RailButton {
                    id: snapshotButton
                    required property var modelData
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: modelData.label
                    iconName: "history"
                    selected: rail.loadedPath === modelData.path
                    onClicked: Store.actions.loadSnapshot(modelData.path)
                    onContextMenuRequested: (x, y) => rail.snapshotMenuRequested(modelData, snapshotButton, x, y)
                }
            }

            Divider { visible: rail.filters.length > 0 }
            Repeater {
                model: rail.filters
                RailButton {
                    id: filterButton
                    required property var modelData
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: modelData.text
                    tooltip: L10n.t("railSavedFilter", [modelData.text, modelData.count])
                    iconName: "list-filter"
                    selected: modelData.selected
                    onClicked: rail.app.applySavedFilter(modelData.text)
                    onContextMenuRequested: (x, y) => rail.filterMenuRequested(modelData.text, filterButton, x, y)
                }
            }
        }
    }
}
