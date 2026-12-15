pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Window
import Meridian

// A history chart on a pane-alt inset: the metric's name and current value
// over 60 right-aligned bars, its scale on the left. `diverging` draws the
// upper series up and the lower series down from a centre axis. The bar
// under the pointer takes the highlight from the latest and shows its value.
Rectangle {
    id: root

    property string label
    property string detail
    property string value
    property var samples: []
    property var lowerSamples: []
    property bool diverging: false
    property real scaleMax: 0.1
    property var formatValue: v => String(v)
    readonly property int slots: 60
    readonly property real chartHeight: diverging ? 56 : 44
    readonly property int sampleCount: diverging ? Math.max(samples.length, lowerSamples.length) : samples.length
    readonly property int leading: Math.max(0, slots - sampleCount)
    property int hovered: -1
    readonly property int highlighted: hovered >= 0 && hovered < sampleCount ? hovered : sampleCount - 1
    readonly property var scaleLabels: diverging
        ? [Format.rate(scaleMax), "0", Format.rate(scaleMax)]
        : [formatValue(scaleMax), formatValue(scaleMax / 2), formatValue(0)]

    function sampleAt(list, index) {
        return index < list.length ? list[index] : 0
    }
    function hoverLabel(index) {
        if (!diverging) {
            const sample = samples[index]
            return isFinite(sample) ? formatValue(sample) : "–"
        }
        const upper = sampleAt(samples, index)
        const lower = sampleAt(lowerSamples, index)
        if (!isFinite(upper) && !isFinite(lower))
            return "–"
        const rate = v => isFinite(v) ? Format.rate(v) : "–"
        return rate(upper) + " / " + rate(lower)
    }

    width: parent ? parent.width : 0
    height: content.height + 2 * Theme.space.s4
    radius: Theme.radius.md
    color: Theme.colors.paneAlt

    Column {
        id: content
        x: Theme.space.s5
        y: Theme.space.s4
        width: parent.width - 2 * Theme.space.s5
        spacing: Theme.space.s3

        Item {
            width: parent.width
            height: Math.max(titles.height, valueText.height)
            Column {
                id: titles
                anchors.left: parent.left
                anchors.right: valueText.left
                anchors.rightMargin: Theme.space.s4
                anchors.bottom: parent.bottom
                MeridianText { width: parent.width; text: root.label; role: MeridianText.Label; elide: Text.ElideRight }
                MeridianText {
                    visible: root.detail.length > 0
                    width: parent.width
                    text: root.detail
                    role: MeridianText.Caption
                    color: Theme.colors.inkMuted
                    elide: Text.ElideRight
                }
            }
            MeridianText {
                id: valueText
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                text: root.value
                role: MeridianText.Code
                tabular: true
                fontWeight: Font.DemiBold
            }
        }

        Item {
            width: parent.width
            height: root.chartHeight

            Column {
                id: scaleColumn
                width: 64
                height: parent.height
                spacing: (height - 3 * Theme.type.codeSm.pixelSize) / 2
                // Counted, not the label array: a new array each poll would
                // recreate the labels.
                Repeater {
                    model: root.scaleLabels.length
                    MeridianText {
                        required property int index
                        width: scaleColumn.width
                        height: Theme.type.codeSm.pixelSize
                        horizontalAlignment: Text.AlignRight
                        verticalAlignment: Text.AlignVCenter
                        fontSizeMode: Text.HorizontalFit
                        minimumPixelSize: 6
                        role: MeridianText.CodeSm
                        tabular: true
                        color: Theme.colors.inkMuted
                        lineHeight: 1
                        text: root.scaleLabels[index] ?? ""
                    }
                }
            }

            Item {
                id: chart
                anchors.left: scaleColumn.right
                anchors.leftMargin: Theme.space.s3
                anchors.right: parent.right
                height: parent.height
                // Bars sit on a pitch of whole window device pixels, so every bar
                // and every separator has the same width at any scale factor and
                // any fractional chart offset. Window.window.devicePixelRatio
                // reflects Wayland fractional scaling (e.g. 1.25x, 1.5x), whereas
                // Screen.devicePixelRatio only reports the integer output scale.
                // Snapping originPx to the window's physical pixel grid keeps
                // every bar edge 0.5 px away from pixel centers so float32
                // rasterization cannot swallow 1 px gaps.
                readonly property real dpr: {
                    const windowDpr = Window.window ? Window.window.devicePixelRatio : 0
                    if (windowDpr > 0)
                        return windowDpr
                    return Screen.devicePixelRatio > 0 ? Screen.devicePixelRatio : 1
                }
                readonly property real liveSceneX: {
                    void x
                    void width
                    void root.x
                    void root.width
                    void (Window.window ? Window.window.width : 0)
                    void dpr
                    return Window.window ? mapToItem(null, 0, 0).x : 0
                }
                // While the window is being resized the bars keep their
                // snapping and move with the pane; they snap again when the
                // resize ends. Snapping on every step re-placed every bar of
                // every chart for each new window width.
                property real sceneX: 0
                Binding on sceneX {
                    when: !Store.windowResizing
                    value: chart.liveSceneX
                    restoreMode: Binding.RestoreNone
                }
                readonly property int leftPx: Math.ceil(sceneX * dpr - 1e-6)
                readonly property int rightPx: Math.floor((sceneX + width) * dpr + 1e-6)
                readonly property int plotPx: Math.max(0, rightPx - leftPx)
                readonly property int gapPx: Math.max(1, Math.round(dpr))
                readonly property int pitchPx: Math.max(gapPx + 1, Math.floor((plotPx + gapPx) / root.slots))
                readonly property int barPx: pitchPx - gapPx
                readonly property real pitch: pitchPx / dpr
                readonly property real barWidth: barPx / dpr
                readonly property int originPx: rightPx - (root.slots * pitchPx - gapPx)
                readonly property real origin: originPx / dpr - sceneX
                readonly property real zeroY: root.diverging ? height / 2 : height
                readonly property real span: root.diverging ? height / 2 : height
                readonly property real effectiveMax: Math.max(0.1, root.scaleMax)

                Rectangle {
                    visible: root.diverging
                    y: chart.zeroY - 0.5
                    width: parent.width
                    height: 1
                    color: Theme.colors.lineStrong
                }

                // One bar per slot, always 60: a model that grew with the
                // history regenerated every bar on each new sample.
                Repeater {
                    objectName: "bars"
                    model: root.slots
                    Item {
                        id: bar
                        required property int index
                        readonly property int sample: index - root.leading
                        readonly property bool present: sample >= 0 && sample < root.sampleCount
                        readonly property bool latest: present && sample === root.highlighted
                        readonly property real x0: (chart.originPx + index * chart.pitchPx) / chart.dpr - chart.sceneX
                        readonly property real upper: present ? root.sampleAt(root.samples, sample) : NaN
                        readonly property real lower: present && root.diverging ? root.sampleAt(root.lowerSamples, sample) : NaN
                        readonly property real upperHeight: isFinite(upper) ? chart.span * Math.max(0, Math.min(1, upper / chart.effectiveMax)) : 0
                        readonly property real lowerHeight: isFinite(lower) ? chart.span * Math.max(0, Math.min(1, lower / chart.effectiveMax)) : 0
                        x: x0
                        Rectangle {
                            visible: bar.upperHeight > 0
                            y: chart.zeroY - bar.upperHeight
                            width: chart.barWidth
                            height: bar.upperHeight
                            color: root.diverging
                                ? (bar.latest ? AppTheme.chartUpper : Qt.alpha(AppTheme.chartUpper, AppTheme.chartHistoryOpacity))
                                : (bar.latest ? Theme.colors.accent : Qt.alpha(AppTheme.chartLine, AppTheme.chartHistoryOpacity))
                        }
                        Rectangle {
                            visible: root.diverging && bar.lowerHeight > 0
                            y: chart.zeroY
                            width: chart.barWidth
                            height: bar.lowerHeight
                            color: bar.latest ? AppTheme.chartLower : Qt.alpha(AppTheme.chartLower, AppTheme.chartHistoryOpacity)
                        }
                    }
                }

                HoverHandler {
                    id: hover
                    onPointChanged: {
                        if (!hovered)
                            return
                        const slot = Math.floor((point.position.x - chart.origin) / chart.pitch)
                        const index = slot - root.leading
                        root.hovered = index >= 0 && index < root.sampleCount ? index : -1
                    }
                    onHoveredChanged: if (!hovered) root.hovered = -1
                }

                // The hovered value, kept inside the chart at both ends.
                Rectangle {
                    visible: root.hovered >= 0 && root.hovered < root.sampleCount
                    readonly property real center: chart.origin + (root.leading + root.hovered) * chart.pitch + chart.barWidth / 2
                    x: Math.max(0, Math.min(chart.width - width, center - width / 2))
                    y: 0
                    width: hoverText.implicitWidth + 2 * Theme.space.s2
                    height: hoverText.implicitHeight + 2 * Theme.space.s1
                    radius: Theme.radius.xs
                    color: Theme.colors.raised
                    MeridianShadow { anchors.fill: parent; z: -1; layers: Theme.shadows.float; radius: Theme.radius.xs }
                    MeridianText {
                        id: hoverText
                        anchors.centerIn: parent
                        role: MeridianText.CodeSm
                        tabular: true
                        text: root.hovered >= 0 ? root.hoverLabel(root.hovered) : ""
                    }
                }
            }
        }
    }
}
