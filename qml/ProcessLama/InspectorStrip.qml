pragma ComponentBehavior: Bound
import QtQuick
import Meridian

// The collapsed inspector: a narrow island that keeps the selection in view.
// The process avatar and pid head a column of live headline metrics (each
// with a short trend), and the process name runs down the spine. A click
// anywhere on it opens the inspector again.
MeridianIsland {
    id: strip

    readonly property var view: Store.app ? (Store.app.inspector ?? ({ hasProcess: false })) : ({ hasProcess: false })
    readonly property bool hasProcess: view.hasProcess === true
    readonly property var row: view.tree ?? null
    readonly property bool useTree: Store.inspectorTreeScope && row !== null
    readonly property var h: view.histories ?? ({})
    readonly property bool networkUnavailable: Store.session.networkUnavailable ?? false
    readonly property real cpu: useTree ? row.cpu : (view.cpu ?? 0)
    readonly property real gpu: useTree ? row.gpu : (view.gpu ?? 0)
    readonly property real rss: useTree ? row.rss : (view.rss ?? 0)
    readonly property real net: useTree ? row.netIn + row.netOut : (view.netIn ?? 0) + (view.netOut ?? 0)
    readonly property bool storageAvailable: useTree ? row.storageAvailable : (view.storageAvailable ?? false)
    readonly property real storage: useTree ? row.storageRead + row.storageWrite
                                            : (view.storageRead ?? 0) + (view.storageWrite ?? 0)
    readonly property string displayName: hasProcess ? view.name : L10n.t("inspector")

    color: opener.containsMouse ? Theme.colors.paneHover : Theme.colors.pane
    Behavior on color { ColorAnimation { duration: Motion.hoverFor(opener.containsMouse) } }

    Accessible.role: Accessible.Pane
    Accessible.name: L10n.t("inspector")

    // Sums two series sample by sample (network in + out); a gap in either
    // stays a gap.
    function combined(a, b) {
        const left = a ?? []
        const right = b ?? []
        const count = Math.min(left.length, right.length)
        const result = []
        for (let index = 0; index < count; ++index)
            result.push(left[left.length - count + index] + right[right.length - count + index])
        return result
    }

    // Splits "26.5 KB/s" into the number and its unit, so a value fits the
    // strip on two short lines.
    function parts(text) {
        const space = text.indexOf(" ")
        return space < 0 ? [text, ""] : [text.slice(0, space), text.slice(space + 1)]
    }

    readonly property var metrics: [
        { label: L10n.t("stripCpu"), name: L10n.t("columnCpu"), value: Format.percent(cpu), warning: cpu >= 50,
          samples: (useTree ? h.treeCpu : h.cpu) ?? [] },
        { label: L10n.t("stripMemory"), name: L10n.t("overviewMemory"), value: Format.bytes(rss),
          samples: (useTree ? h.treeRss : h.rss) ?? [] },
        { label: L10n.t("stripGpu"), name: L10n.t("columnGpu"), value: Format.percent(gpu),
          samples: (useTree ? h.treeGpu : h.gpu) ?? [] },
        { label: L10n.t("stripNetwork"), name: L10n.t("tabNetwork"),
          value: networkUnavailable ? "—" : Format.rate(net),
          samples: networkUnavailable ? [] : combined(useTree ? h.treeNetIn : h.netIn, useTree ? h.treeNetOut : h.netOut) },
        { label: L10n.t("stripStorage"), name: L10n.t("overviewStorage"),
          value: storageAvailable ? Format.rate(storage) : "—",
          samples: storageAvailable ? combined(useTree ? h.treeStorageRead : h.storageRead,
                                                 useTree ? h.treeStorageWrite : h.storageWrite) : [] }
    ]

    // Underneath everything: a click that no control takes opens the pane.
    MouseArea {
        id: opener
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        onClicked: Store.setInspectorOpen(true)
    }

    PaneToggle {
        id: toggle
        edge: Qt.RightEdge
        open: false
        x: Math.round((parent.width - width) / 2)
        y: AppTheme.paneToggleTop
        onClicked: Store.setInspectorOpen(true)
    }

    Column {
        id: summary
        anchors.top: toggle.bottom
        anchors.topMargin: Theme.space.s5
        width: parent.width
        spacing: Theme.space.s2

        ProcessIcon {
            anchors.horizontalCenter: parent.horizontalCenter
            visible: strip.hasProcess
            avatarSize: MeridianAvatar.Medium
            name: strip.displayName
            iconUrl: strip.hasProcess ? strip.view.iconUrl : ""
        }
        MeridianIcon {
            anchors.horizontalCenter: parent.horizontalCenter
            visible: !strip.hasProcess
            name: "activity"
            color: Theme.colors.inkFaint
        }
        MeridianText {
            visible: strip.hasProcess
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            role: MeridianText.CodeSm
            tabular: true
            color: Theme.colors.inkMuted
            elide: Text.ElideRight
            text: strip.hasProcess ? String(strip.view.pid) : ""
        }

        Item { width: 1; height: Theme.space.s3 }
        MeridianHairline {
            visible: strip.hasProcess
            anchors.horizontalCenter: parent.horizontalCenter
            width: parent.width - 2 * Theme.space.s4
        }
        Item { width: 1; height: Theme.space.s3 }

        Repeater {
            model: strip.hasProcess ? strip.metrics.length : 0
            Column {
                id: metric
                required property int index
                readonly property var entry: strip.metrics[index] ?? ({})
                readonly property var split: strip.parts(entry.value ?? "")
                width: summary.width
                bottomPadding: Theme.space.s4
                Accessible.role: Accessible.StaticText
                Accessible.name: (entry.name ?? "") + ": " + (entry.value ?? "")

                MeridianText {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    role: MeridianText.Overline
                    color: Theme.colors.inkMuted
                    elide: Text.ElideRight
                    text: metric.entry.label ?? ""
                }
                MeridianText {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    role: MeridianText.CodeSm
                    tabular: true
                    fontWeight: Font.DemiBold
                    color: metric.entry.warning ? Theme.colors.warning : Theme.colors.ink
                    elide: Text.ElideRight
                    text: metric.split[0]
                }
                MeridianText {
                    visible: text.length > 0
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    role: MeridianText.Caption
                    color: Theme.colors.inkMuted
                    elide: Text.ElideRight
                    text: metric.split[1]
                }
                Sparkline {
                    visible: (metric.entry.samples ?? []).length > 1
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: summary.width - 2 * Theme.space.s4
                    height: Theme.space.s6
                    samples: metric.entry.samples ?? []
                    lineColor: metric.entry.warning ? Theme.colors.warning : AppTheme.chartLine
                    endpointColor: lineColor
                }
            }
        }
    }

    // The spine: the process name, read top to bottom, in the space the
    // metrics leave.
    Item {
        anchors.top: summary.bottom
        anchors.topMargin: Theme.space.s4
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space.s6
        width: parent.width
        clip: true
        MeridianText {
            visible: parent.height > Theme.space.s10
            anchors.centerIn: parent
            width: parent.height
            rotation: 90
            horizontalAlignment: Text.AlignLeft
            role: MeridianText.Label
            color: strip.hasProcess ? Theme.colors.inkMuted : Theme.colors.inkFaint
            elide: Text.ElideRight
            text: strip.hasProcess ? strip.displayName : L10n.t("noProcessSelected")
        }
    }
}
